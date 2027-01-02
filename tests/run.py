#!/usr/bin/env python3
"""oblong in a real uwc: uwc runs as a window in Xvfb with software OpenGL, xdotool moves the pointer, and the checks
read px from the screen and the state of both programs.

    cargo build && python3 tests/run.py [SECTION...]

Needs Xvfb, xdotool, python3-pil, fontconfig, for `controls` pulseaudio and pactl, for `notes` dbus-daemon, gdbus and
notify-send, and a uwc: UWC=PATH, or `uwc` in the PATH. Sections have an X screen, a uwc and temporary directories of
their own, and run at the same time. Never sleep for something to happen: `check` polls.
"""
import atexit, json, os, pwd, re, shutil, socket, struct, subprocess, sys, tempfile, threading, time
from concurrent.futures import ThreadPoolExecutor
from PIL import Image, ImageChops

HERE = os.path.dirname(os.path.abspath(__file__))
OBLONG = os.environ.get("OBLONG", HERE + "/../target/debug/oblong")
UWC = os.environ.get("UWC") or shutil.which("uwc") or sys.exit("no uwc: set UWC=PATH")
TIMEOUT = 15
W, H = 1280, 800   # what uwc makes its window
SUPER, ESC, K2 = 125, 1, 3   # evdev codes
K3, TAB, I_, ENTER, H_, SHIFT, Z, X, ALT = 4, 15, 23, 28, 35, 42, 44, 45, 56
BLACK, ACCENT, LINE, URGENT = (0, 0, 0), (0x00, 0x55, 0x77), (0x2c, 0x2c, 0x2c), (0xcc, 0x48, 0x48)

DIR = env = ipc = lines = None
started, failed = [], 0


ANYTHING = object()   # that counts as true


def poll(fn, want=ANYTHING, saw=None):
    end = time.monotonic() + TIMEOUT
    while True:
        got = fn()
        if saw is not None and got not in saw:
            saw.append(got)
        if (got == want if want is not ANYTHING else got) or time.monotonic() > end:
            return got
        time.sleep(0.03)


def check(what, fn, want=True):
    """Whether `fn()` becomes `want`."""
    global failed
    def there():
        # (What it looks into may not be there yet: that is no answer, but no reason to give up before the time is over.)
        try:
            return fn()
        except (IndexError, KeyError, TypeError) as e:
            return f"nothing there ({e!r})"
    saw = []
    got = poll(there, want, saw)
    failed += got != want
    # (What it was before may say more: what waits for this may have given up by now.)
    was = f", after {', '.join(map(repr, saw[-4:-1]))}" if len(saw) > 1 else ""
    print(f"  {'ok  ' if got == want else 'FAIL'} {what}" + ("" if got == want else f": {got!r}{was}, not {want!r}"), flush=True)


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


def start(config="", before=lambda: None, screens=None):
    """An X screen, uwc in it, and oblong. `screens`: uwc on monitors that nobody sees, "1000x600,800x600"."""
    global DIR, env, log
    DIR = tempfile.mkdtemp(prefix="oblong-test-")
    log = open(DIR + "/log", "a")
    atexit.register(clean)
    for d in ("run", "config/oblong", "system/oblong", "state", "cache"):
        os.makedirs(f"{DIR}/{d}", 0o700)
    r, w = os.pipe()
    env = dict(os.environ)
    spawn(["Xvfb", "-displayfd", str(w), "-screen", "0", f"{W}x{H}x24", "-fbdir", DIR], pass_fds=[w])
    os.close(w)
    display = os.fdopen(r).readline().strip() or sys.exit("Xvfb did not start")
    env.update(DISPLAY=":" + display, XDG_RUNTIME_DIR=DIR + "/run", XDG_STATE_HOME=DIR + "/state", HOME=DIR, LC_ALL="C.UTF-8",
               RUST_LOG="error", XDG_CACHE_HOME=DIR + "/cache", XDG_CONFIG_HOME=DIR + "/config", XDG_CONFIG_DIRS=DIR + "/system", OBLONG_LOOKS=DIR + "/looks", LIBGL_ALWAYS_SOFTWARE="1",
               UWC_DEBUG_INPUT="1", LP_NUM_THREADS="1", TZ="UTC")
    # (Never the bus of whoever runs this: oblong would take their notifications.)
    env.update(DBUS_SESSION_BUS_ADDRESS=f"unix:path={DIR}/no-bus", DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={DIR}/no-bus")
    env.pop("WAYLAND_DISPLAY", None)
    write("uwc.kdl", "options { open-ms 0; view-ms 0; root-color \"#406040\"; }\n")
    spawn([UWC, "-c", DIR + "/uwc.kdl"] + (["--headless", screens] if screens else []))
    connect()
    screens or poll(lambda: px(640, 400) == (0x40, 0x60, 0x40))
    if config is not None:
        write("config/oblong/config.kdl", config)
    # (The list of the keys shows by itself the first time, and takes the keyboard.)
    os.mkdir(DIR + "/state/oblong"), write("state/oblong/keys-shown", "")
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
    """The texts in the bar. (None yet: nothing in it.)"""
    return [c["text"] for b in panels("bar")[:1] for c in b["contents"]]


def cell(text):
    """The middle of what shows this in the bar."""
    c = poll(lambda: next((c for b in panels("bar")[:1] for c in b["contents"] if text in c["text"]), None)) or sys.exit(f"no {text} in the bar")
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


def choosing():
    """Whether there is a part of the screen to choose, also for uwc: before that a click goes to what is below."""
    return len(panels("shot")) == 1 and "oblong-screenshot" in str(uwc("state")["keyboard_focus"])


def settled(fn):
    """What it is once it stays the same."""
    was, now = None, fn()
    while was != now:
        time.sleep(0.3)
        was, now = now, fn()
    return now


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
    start('canvas timeout="8s"; bar { show "tag-switch"; }')
    move(20, 780)
    a = window("Alpha", 100, 100, 500, 300)
    beta = window("Beta", 1500, 300, 500, 300)
    uwc("view 2"), window("Gamma", 0, 0, 500, 300), uwc("view 1")
    uwc(f"focus {a}"), uwc("panto 0 0")
    view = lambda: (v := uwc("state")["monitors"][0]["viewport"], (v["x"], v["y"]))[1]
    check("at the origin", view, (0, 0))
    check("the bar of the tag switch has gone", lambda: panels("bar"), [])
    # Behind Beta in one frame, so not on the map.
    delta = window("Delta", 900, 0, 200, 200)
    uwc(f"tab-into {delta} {beta}"), uwc(f"focus {beta}"), uwc(f"focus {a}"), uwc("panto 0 0")
    check("it answers", lambda: oblong("canvas").returncode, 0)
    check("one for the frame", lambda: len(json.loads(oblong("state").stdout)["map"]["windows"]), 2)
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
    uwc("view 1"), uwc("bookmark save 3"), uwc(f"focus {a}"), uwc("panto 0 0")
    uwc("zone set 1 0 1000 1000 600 work")
    c = lambda: json.loads(oblong("state").stdout)["map"] or dict.fromkeys(["chosen", "naming"])
    def tap(code, *held):
        for k, down in [*((h, True) for h in held), (code, True), (code, False), *((h, False) for h in held)]:
            key(k, down)
    # (oblong hears of it a moment after uwc has done it; the zone came last.)
    poll(lambda: "work" in str(c().get("places")) and len(c().get("windows", {})) == 2)
    tap(TAB)
    check("Tab goes through what is there", lambda: c()["chosen"], f"Window({beta})")
    tap(TAB)
    check("zones too", lambda: c()["chosen"], 'Zone("work")')
    picture("zones")
    tap(ENTER)
    check("Enter goes to it", panels, [])
    check("all of it is on the screen", lambda: (v := uwc("state")["monitors"][0]["viewport"], v["y"] > 800)[1])
    def again():
        oblong("canvas")
        check("the map again", lambda: uwc("state")["keyboard_focus"], {"layer": "oblong-canvas"})
    again()
    tap(Z)
    for k in (H_, I_):
        tap(k)
    check("z asks for a name", lambda: c()["naming"], "hi")
    picture("naming")
    tap(ENTER)
    check("and makes a zone of the view", lambda: [z["name"] for z in uwc("state")["zones"]], ["hi", "work"])
    check("which the map has too", lambda: 'Zone("hi")' in c().get("places", []))
    tap(TAB, SHIFT), tap(TAB, SHIFT), tap(TAB, SHIFT)
    check("Shift+Tab goes back", lambda: c()["chosen"], 'Zone("hi")')
    tap(X)
    check("x takes it away", lambda: [z["name"] for z in uwc("state")["zones"]], ["work"])
    tap(K3, ALT)
    check("Alt and a digit: a bookmark", lambda: uwc("state")["monitors"][0]["viewport"]["y"] < 800)
    # A window is moved with the pointer: it ends up as far away as the pointer went.
    uwc("zone remove work"), uwc("panto 0 0"), time.sleep(0.5)
    check("no map", panels, []), again()
    where = lambda i: next((w["x"], w["y"]) for w in uwc("state")["windows"] if w["id"] == i)
    was = where(beta)
    at = lambda: next(p["windows"][str(beta)] for p in [c()])
    x, y = at()
    x, y = 640 - 360 + x, 180 + y
    move(x, y)
    subprocess.run(["xdotool", "mousedown", "1"], env=env)
    for i in range(1, 6):
        move(x - 20 * i, y + 4 * i)
    check("a window comes along", lambda: where(beta)[0] < was[0] - 200 and where(beta)[1] > was[1] + 20)
    subprocess.run(["xdotool", "mouseup", "1"], env=env)
    check("the view stays", view, (0, 0))
    # And let go of on another tag it goes there.
    now = settled(lambda: (where(beta), at()))
    x, y = 640 - 360 + now[1][0], 180 + now[1][1]
    move(x, y)
    subprocess.run(["xdotool", "mousedown", "1"], env=env)
    tag2 = c()["tags"]["2"]
    move(x + 20, y + 20), move(640 - 360 + tag2[0], 180 + tag2[1])
    subprocess.run(["xdotool", "mouseup", "1"], env=env)
    check("on another tag", lambda: next(w["tags"] for w in uwc("state")["windows"] if w["id"] == beta), 2)
    check("where it was", lambda: where(beta), now[0])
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
    oblong("launcher")
    ready()
    typed("note buy milk")
    check("something to write down", lambda: l().get("applications"), ["buy milk"])
    press("Return")
    notes_ = lambda: open(DIR + "/Documents/notes.txt").read()
    check("it is", notes_, "buy milk\n")
    oblong("launcher")
    ready()
    typed("milk")
    check("found again", lambda: l().get("applications"), ["buy milk"])
    press("Delete")
    check("Delete: away with it", lambda: (l().get("applications"), notes_()), ([], ""))
    press("Escape")
    oblong("launcher")
    ready()
    typed(":rightwards arrow")
    check("a sign by its name", lambda: l().get("chosen"), "\u2192  rightwards arrow")
    press("ctrl+u"), typed(":heart")
    check("emoji", lambda: len(l().get("applications", [])), 3)
    picture("signs")
    press("Return")
    check("copied", lambda: (panels("launcher"), len(panels("message"))), ([], 1))
    oblong("launcher")
    ready()
    typed("10 inch in cm")
    check("units", lambda: l().get("applications"), ["25.4 cm"])
    press("Escape")
    check("only its own file was written", lambda: sorted(os.listdir(DIR + "/state/oblong")), ["keys-shown", "launched"])


def pactl(*args):
    return subprocess.run(["pactl", *args], env=env, capture_output=True, text=True, timeout=TIMEOUT).stdout


def levels():
    return json.loads(oblong("state").stdout)["levels"]


def controls():
    """Volume, speakers and a microphone in a real PulseAudio: keys, sliders, and what others change. (PipeWire is in
    nix/test.nix.)"""
    start("bar { right \"volume\"; }")
    check("without a sound server there is no volume", lambda: ("vol" in " ".join(bar()), levels()["output"]) == (False, None))
    check("and a command says so", lambda: "no sound server" in oblong("volume", "+5").stderr)
    pulse("One", "Two")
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
    check("a click: the controls", lambda: [r["label"] for r in c().get("rows", [])], ["Volume", "One", "Two", "Microphone", "Night light", "Stay awake", "Do not disturb", "Game mode"])
    check("which speakers", lambda: (row("One").get("on"), row("Two").get("on")), (True, False))
    picture("controls")
    p = c()
    left, top, high = (W - p["width"]) / 2, 28 + (H - 28 - p["height"]) / 2, (p["height"] - 12) / 8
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
    press = lambda *codes: [(key(c, True), key(c, False)) for c in codes]
    down, delete, d, c = 108, 111, 32, 46
    poll(lambda: "oblong-inbox" in str(uwc("state")["keyboard_focus"]))
    press(down, down)
    # (The chosen one moves down.)
    send("Just now")
    check("one more meanwhile", lambda: summaries(False), ["Just now", "Copying more", "Battery", "Hello you"])
    press(delete)
    check("a key removes the last, as it was chosen", lambda: summaries(False), ["Just now", "Copying more", "Battery"])
    check("its program is told", lambda: f"NotificationClosed (uint32 {one}, uint32 2)" in signals())
    press(d)
    check("do not disturb", lambda: json.loads(oblong("state").stdout)["quiet"])
    press(c)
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
    # (oblong tells of it before uwc shows it.)
    on_it = lambda: uwc("state")["cursor"].get("under") == "layer:oblong-notifications"
    move(W - 10 - 400 + 30, 28 + 10 + h - 20)
    check("the pointer is on its buttons", lambda: (on_it(), pop().get("height")), (True, h))
    click(W - 10 - 400 + 30, 28 + 10 + h - 20)
    check("a click on a button", lambda: p.poll() is not None and p.stdout.read(), "later\n")
    check("with a token for the focus", lambda: "ActivationToken" in signals())
    check("and it is gone", lambda: panels("notes"), [])
    p = subprocess.Popen(["notify-send", "-w", "-A", "default=Open", "-A", "yes=Yes", "-A", "later=Later", "Again", "now"], env=env,
                         stdout=subprocess.PIPE, text=True)
    started.append(p)
    check("another one", lambda: summaries(), ["Again"])
    move(300, 700)
    oblong("notifications")
    check("in the list", lambda: "oblong-inbox" in str(uwc("state")["keyboard_focus"]))
    press(10), press(3)  # 9: it has no such button
    check("without a mouse: 2 is its second button", lambda: p.poll() is not None and p.stdout.read(), "later\n")
    press(1)
    check("Escape closes it", inbox, [])

    oblong("dismiss")
    config = lambda: open(DIR + "/config/oblong/config.kdl").read()
    send("-a", "Noisy", "First")
    check("one of a noisy program", lambda: summaries(), ["First"])
    oblong("notifications")
    poll(lambda: "oblong-inbox" in str(uwc("state")["keyboard_focus"]))
    press(102), press(50)  # home, m
    check("M: muted, in oblong's config", lambda: 'mute "Noisy"' in config())
    press(1)
    missed = lambda: next((t for t in bar() if "missed" in t), None)
    before = settled(missed)
    send("-a", "noisy", "-u", "critical", "Second")
    check("in the list", lambda: summaries(False)[:1], ["Second"])
    stays("but it does not show, and is not counted", lambda: (summaries(), missed()), ([], before))
    oblong("notifications")
    poll(lambda: "oblong-inbox" in str(uwc("state")["keyboard_focus"]))
    picture("muted")
    press(102), press(50)
    check("M again: not any more", lambda: "mute" in config(), False)
    press(111), press(111), press(1)
    check("both away", lambda: [n for n in summaries(False) if n in ("First", "Second")], [])

    focused = lambda: next((w["title"] for w in uwc("state")["windows"] if w["focused"]), None)
    uwc("close " + str(next(w["id"] for w in uwc("state")["windows"] if w["title"] == "Other")))
    check("one window", lambda: len(uwc("state")["windows"]), 1)
    uwc("view 2")
    check("on another tag", lambda: (tags(), focused()), ([2], None))
    send("-h", "string:desktop-entry:" + app, "Mail for you")
    check("it shows", lambda: summaries(), ["Mail for you"])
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


def fakes():
    """The programs of examples/fakes.rs, on two buses. What they are asked to do goes to the file `said`."""
    for kind in ("session", "system"):
        at = f"unix:path={DIR}/run/{kind}"
        # (The session's rules for both: a system bus lets nobody but root have a name.)
        spawn(["dbus-daemon", "--session", "--nofork", f"--address={at}"])
        env[f"DBUS_{kind.upper()}_BUS_ADDRESS"] = at
        poll(lambda: os.path.exists(f"{DIR}/run/{kind}"))
    # (As themes have them: made of lines, and black.)
    os.makedirs(DIR + "/icons/hicolor/scalable/apps")
    with open(DIR + "/icons/hicolor/scalable/apps/mail.svg", "w") as f:
        f.write('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M0 0h16v16H0z"/></svg>')
    global pretend
    pretend = spawn([os.path.dirname(OBLONG) + "/examples/fakes"], stdout=open(DIR + "/said", "w"), stdin=subprocess.PIPE)


def pulse(*sinks):
    """A real PulseAudio with these speakers, and a microphone."""
    env.pop("PULSE_SERVER", None)
    spawn(["pulseaudio", "-n", "--daemonize=no", "--exit-idle-time=-1", "--use-pid-file=no", "-L", "module-native-protocol-unix",
           *(a for n in sinks for a in ("-L", f"module-null-sink sink_name={n} sink_properties=device.description={n}")),
           "-L", "module-null-source source_name=mic description=Mic"], env={**env, "DBUS_SESSION_BUS_ADDRESS": "disabled:"})
    poll(lambda: "Server Name" in pactl("info"))
    pactl("set-default-sink", sinks[0]), pactl("set-default-source", "mic")
    check("the server", lambda: pactl("get-default-sink").strip(), sinks[0])


def media():
    """What plays, how loud each program is, the power profile, a battery, and the calendar."""
    def before():
        battery = {"type": "Battery", "status": "Discharging", "capacity": "12"}
        os.makedirs(DIR + "/power/BAT0")
        for name, text in battery.items():
            write("power/BAT0/" + name, text + "\n")
        env["OBLONG_POWER_SUPPLY"] = DIR + "/power"
        fakes()
    said = lambda: open(DIR + "/said").read()
    start('bar { left "media"; right "caps-lock" "battery"; }', before=before)
    pulse("One")
    check("who plays what", lambda: "Someone, Else - Song 1" in bar())
    check("the battery", lambda: "bat 12%" in bar())
    check("and that it is low", lambda: [n["summary"] for n in json.loads(oblong("state").stdout)["notifications"]], ["The battery is at 12%"])
    oblong("dismiss")
    click(cell("Song"), 14, 3)
    check("a right click: the next one", lambda: "Someone, Else - Song 2" in bar())
    oblong("media", "previous")
    check("a command", lambda: "player Previous" in said())
    check("no such command", lambda: "takes toggle" in oblong("media", "louder").stderr)
    key(58, True), key(58, False)
    check("Caps Lock", lambda: "caps" in bar())
    key(58, True), key(58, False)
    check("and off", lambda: "caps" in bar(), False)

    spawn(["pacat", "--client-name=Radio", "--volume=32768", "/dev/zero"])
    spawn(["pacat", "--client-name=Ding", "--property=media.role=event", "/dev/zero"])
    c = lambda: (panels("controls") or [{}])[0]
    row = lambda label: next((r for r in c().get("rows", []) if r["label"] == label), {})
    labels = lambda: [r["label"] for r in c().get("rows", [])]
    press = lambda c, n=1: [(key(c, True), key(c, False)) for _ in range(n)]
    up, down, enter, right, left = 103, 108, 28, 106, 105
    oblong("controls")
    check("everything there is", labels, ["Volume", "Radio", "Microphone", "Playing", "Night light", "Stay awake", "Do not disturb", "Game mode",
                                          "Power profile", "Network", "Bluetooth"])
    check("how loud that program is", lambda: row("Radio").get("text"), "50%")
    picture("media")
    poll(lambda: "oblong-controls" in str(uwc("state")["keyboard_focus"]))
    loud = lambda: re.findall(r"(\d+)%", pactl("list", "sink-inputs").split('"Radio"')[0].split("Sink Input")[-1])[:1]
    press(down), press(right, 2)
    check("the arrows", lambda: (row("Radio").get("text"), loud()), ("60%", ["60"]))
    press(enter)
    check("Enter: no sound", lambda: row("Radio").get("quiet"))
    press(right)
    check("louder is sound again", lambda: (row("Radio").get("quiet"), row("Radio").get("text")), (False, "65%"))
    radio = pactl("list", "sink-inputs").split('"Radio"')[0].split("Sink Input #")[-1]
    pactl("set-sink-input-volume", radio.split()[0], "20%")
    check("what another program changes", lambda: row("Radio").get("text"), "20%")
    press(down, 2), press(enter)
    check("it pauses", lambda: row("Paused").get("text"), "Someone, Else - Song 2")
    spawn(["pacat", "--client-name=Tune", "/dev/zero"])
    check("another row above it", lambda: "Tune" in labels())
    press(left)
    check("the one before", lambda: said().count("Previous"), 2)
    press(down, 5), press(right)
    check("another power profile", lambda: (row("Power profile").get("text"), "profile performance" in said()), ("performance", True))
    press(right)
    check("around", lambda: row("Power profile").get("text"), "power saver")
    press(up, 2), press(enter)
    check("do not disturb", lambda: (row("Do not disturb").get("on"), json.loads(oblong("state").stdout)["quiet"]), (True, True))
    press(ESC)

    oblong("set", 'bar { clock format="%H o\'clock"; }')
    click(cell("clock"), 14)
    month = lambda: (panels("calendar") or [{}])[0].get("month")
    this = time.strftime("%Y-%m", time.gmtime())
    check("a click on the clock", month, this)
    picture("calendar")
    poll(lambda: "oblong-calendar" in str(uwc("state")["keyboard_focus"]))
    press(right, 12)
    check("a year later", month, f"{int(this[:4]) + 1}{this[4:]}")
    press(enter)
    check("back to today", month, this)
    press(ESC)
    check("and away", month, None)


def tools():
    """What the launcher does besides programs, timers, staying awake, colors, later screenshots, and films."""
    os.environ["PATH"] += os.pathsep + "/usr/sbin"
    start('idle { dim "1s"; lock "never"; screen-off "never"; }; timer { sound false; }')
    paste = lambda *a: subprocess.run(["wl-paste", "-n", *a], env=env, capture_output=True, timeout=TIMEOUT).stdout
    typed = lambda text: subprocess.run(["xdotool", "type", text], env=env)
    enter = lambda: (key(ENTER, True), key(ENTER, False))
    names = lambda: (panels("launcher") or [{}])[0].get("applications")
    message = lambda: [n["summary"] for n in json.loads(oblong("state").stdout)["notifications"]]
    def launch(text):
        oblong("launcher")
        poll(lambda: "oblong-launcher" in str(uwc("state")["keyboard_focus"]))
        typed(text)
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    launch("12.5 * 3")
    check("a calculation", names, ["37.5"])
    enter()
    check("Enter copies it", lambda: paste(), b"37.5")
    launch("5 km in mi")
    check("units", names, ["3.106856 mi"])
    key(ESC, True), key(ESC, False)
    launch("> touch $HOME/ran")
    enter()
    check("a command", lambda: os.path.exists(DIR + "/ran"))
    launch("stay aw")
    check("what oblong can do", names, ["Stay awake"])
    enter()
    check("in the bar", lambda: "awake" in bar())
    move(640, 400)
    stays("it is not dimmed", lambda: panels("dim"), [], 2)
    oblong("awake", "45m")
    check("for some time", lambda: "awake 45m" in bar())
    click(cell("awake"), 14)
    check("a click ends it", lambda: "awake" in " ".join(bar()), False)
    check("and it is dimmed", lambda: len(panels("dim")), 1)
    oblong("set", 'idle { dim "never"; }')

    launch("timer 10m green tea")
    enter()
    check("a timer", lambda: "green tea 10m" in bar())
    check("said by a command", lambda: oblong("timer").stdout, "10m green tea\n")
    oblong("timer", "1s", "egg")
    check("the time is up", message, ["egg"])
    check("the other one goes on", lambda: "green tea 10m" in bar())
    click(cell("tea"), 14, 3)
    check("a right click stops it", lambda: oblong("timer").stdout, "")
    oblong("dismiss")

    move(640, 400)
    oblong("color")
    check("the screen stands still", choosing)
    picture("color")
    poll(lambda: "oblong-screenshot" in str(uwc("state")["keyboard_focus"]))
    move(641, 420)
    subprocess.run(["xdotool", "click", "1"], env=env)
    check("the color of a point", lambda: paste(), b"#406040")
    check("and it moves again", lambda: len(panels("shot")), 0)
    oblong("screenshot", "screen", "1s")
    check("a screenshot, later", lambda: paste("-t", "image/png")[:4], b"\x89PNG")

    films = lambda: [f for f in (os.listdir(DIR + "/Videos/Recordings") if os.path.isdir(DIR + "/Videos/Recordings") else [])]
    size = lambda: tuple(int(v) for v in re.findall(r"(\d{2,5})x(\d{2,5})", film.stderr)[0])
    if not shutil.which("wf-recorder") or not shutil.which("ffmpeg"):
        print("  skipped: films (no wf-recorder or ffmpeg)")
        return
    for what, how in (("the screen", []), ("a part", ["part"])):
        was = set(films())
        oblong("record", *how)
        if how:
            check("to choose", choosing)
            poll(lambda: "oblong-screenshot" in str(uwc("state")["keyboard_focus"]))
            move(100, 100)
            subprocess.run(["xdotool", "mousedown", "1"], env=env)
            move(200, 200), move(301, 251)
            subprocess.run(["xdotool", "mouseup", "1"], env=env)
        check(f"{what}: it records", lambda: "rec " in " ".join(bar()))
        # (Something has to change on the screen.)
        for i in range(12):
            uwc(f"set root-color \"#4060{40 + i}\"")
            time.sleep(0.1)
        check("a film grows", lambda: len(set(films()) - was), 1)
        check("uwc knows that it is watched", lambda: len(uwc("state")["watched"]), 1)
        check("which is no news", lambda: "sharing" in " ".join(bar()), False)
        click(cell("rec "), 14)
        check("a click ends it", lambda: "rec " in " ".join(bar()), False)
        film = subprocess.run(["ffmpeg", "-i", f"{DIR}/Videos/Recordings/{(set(films()) - was).pop()}"], capture_output=True, text=True)
        check("it is a film", size, (W, H) if not how else (200, 150))
    other = spawn(["wf-recorder", "-f", DIR + "/other.mkv", "-c", "libx264"], stdin=subprocess.DEVNULL)
    check("another program looks: that shows, and at what", lambda: "sharing the screen" in bar())
    picture("sharing")
    other.kill(), other.wait()
    check("until it ends", lambda: "sharing" in " ".join(bar()), False)


def lists():
    """The tray, networks and Bluetooth, with examples/fakes.rs as the programs that oblong asks."""
    said = lambda: open(DIR + "/said").read().split("\n")
    start('bar { right "tray" "bluetooth" "network"; }', before=fakes)
    state = lambda: json.loads(oblong("state").stdout)["list"]
    title = lambda: (state() or {}).get("title")
    rows = lambda: [r and r["text"] for r in (state() or {"rows": []})["rows"]]
    row = lambda text: next((r for r in (state() or {"rows": []})["rows"] if r and r["text"] == text), None)
    note = lambda: (state() or {}).get("note")
    # (Asked once: the list can change between two questions.)
    chosen = lambda: (r := s["rows"][s["at"]]) and r["text"] if (s := state()) and s["rows"] else None
    press = lambda c: (key(c, True), key(c, False))
    up, down, enter, right, left, delete = 103, 108, 28, 106, 105, 111
    shown = lambda: poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    def choose(text):
        # (It is told as open before it is on the screen, and only then it has the keyboard.)
        shown()
        for _ in range(20):
            if (now := chosen()) == text:
                return
            press(down)
            # (One key at a time: one that is still on its way would move on from what was found.)
            poll(lambda: chosen() != now)
        check("to choose " + text, chosen, text)
    def middle(text):
        """Where this row is, under the bar."""
        p, all_ = panels("list")[0], state()["rows"]
        h = round(13 * 2.2)
        above = sum(9 if r is None else h for r in all_[:rows().index(text)])
        return p["x"] + p["width"] / 2, 28 + 1 + h + above + h / 2

    check("both programs are in the bar", lambda: {"Radio", "Mail"} <= set(bar()))
    check("with their pictures", lambda: [c["picture"] for c in panels("bar")[0]["contents"] if c["text"] in ("Radio", "Mail")], [True, True])
    check("one that it sent", lambda: px(cell("Radio"), 14), (255, 0, 0))
    check("and a black file: in the color of text", lambda: px(cell("Mail"), 14), (0x78, 0x78, 0x78))
    picture("tray")
    oblong("set", "bar { tray { pictures false; }; }")
    check("or names", lambda: any(c["picture"] for c in panels("bar")[0]["contents"]), False)
    oblong("reload")
    r = subprocess.run([OBLONG, "doctor"], env=env, capture_output=True, text=True, timeout=TIMEOUT).stdout.splitlines()
    check("the doctor knows them", lambda: {l.split()[1]: l.split()[0] for l in r if l.split()[1:2] in (["network"], ["Bluetooth"], ["notifications"])},
          {"network": "ok", "Bluetooth": "ok", "notifications": "ok"})
    check("and says whether the screen can be shared", lambda: sum(l.split()[1:2] == ["sharing"] for l in r), 1)
    click(cell("Radio"), 14)
    check("a click", lambda: "activate Radio" in said())
    click(cell("Radio"), 14, 5)
    check("the wheel", lambda: "scroll 1 vertical" in said())
    stays("neither opens anything", state, None, 0.2)
    click(cell("Radio"), 14, 3)
    check("the right button: its menu", rows, ["Play", None, "Not now", "Sound"])
    check("what is not on", lambda: (row("Play")["on"], row("Not now")["dim"]), (False, True))
    check("it is under it", lambda: (p := panels("list")[0])["x"] <= cell("Radio") <= p["x"] + p["width"])
    check("right below the bar", lambda: (px(panels("list")[0]["x"] + 50, 28), px(panels("list")[0]["x"] + 50, 30)), (LINE, BLACK))
    move(*middle("Sound")), move(middle("Sound")[0] + 3, middle("Sound")[1])
    check("the pointer chooses", chosen, "Sound")
    picture("tray-menu")
    click(*middle("Sound"))
    check("a menu in it", rows, ["< Sound", "Loud", "Quiet"])
    press(left)
    check("back", chosen, "Sound")
    press(up), press(up), press(enter)
    check("Enter chooses", lambda: "chosen 1" in said())
    check("and it closes", state, None)
    click(cell("Radio"), 14, 3)
    check("it is on now", lambda: row("Play")["on"], True)
    shown()
    click(300, 600)
    check("a click beside it closes it", state, None)
    click(cell("Mail"), 14)
    check("a program that has only a menu", title, "Mail")
    shown()
    click(cell("Mail"), 14)
    check("again: gone", state, None)
    oblong("tray")
    check("all of them, with the keyboard", lambda: sorted(rows()), ["Mail", "Radio"])
    choose("Radio"), press(right)
    check("Right: the menu, and the way back", lambda: rows()[:2], ["< Tray", "Play"])
    press(left)
    check("Left", chosen, "Radio")
    picture("tray-list")
    press(ESC)
    check("Escape", state, None)

    check("not connected to Wi-Fi: nothing in the bar", lambda: "Home" in bar(), False)
    oblong("network")
    check("networks", rows, ["Wi-Fi", None, "Cable enp5s0", None, "Neighbour", "Home", "Café", "School", "Hidden network", None, "Work"])
    check("each once, the best", lambda: (row("Home")["right"], row("Café")["right"]), ("80%", "open, 60%"))
    check("Enter would not turn all of it off", chosen, "Neighbour")
    check("it looks for them", lambda: "scan" in said())
    picture("network")
    choose("Café"), press(enter)
    check("an open one", lambda: (row("Café") or {}).get("on"), True)
    check("the bar", lambda: "Café" in bar())
    choose("Home"), press(enter)
    check("it wants a password", lambda: state()["letters"], 0)
    press(30), press(48)
    check("typed", lambda: state()["letters"], 2)
    picture("password-wifi")
    press(enter)
    check("wrong", lambda: (note(), state()["letters"]), ("Home: it did not connect: is the password right?", 0))
    check("which is not kept", lambda: said().count("forget Home"), 1)
    for c in (38, 24, 31, 20, 28):   # lost
        press(c)
    check("no address is another matter", lambda: "address" in (note() or "") and state()["letters"] is None)
    choose("Home")
    check("and it is known now", lambda: row("Home")["right"], "known, 80%")
    press(delete)
    check("until it is forgotten", lambda: row("Home")["right"], "80%")
    press(enter)
    check("once more", lambda: state()["letters"], 0)
    for c in (46, 24, 19, 19, 18, 46, 20, 57, 35, 24, 19, 31, 18):   # correct horse
        press(c)
    press(enter)
    check("right", lambda: (row("Home") or {}).get("on"), True)
    check("what it heard", lambda: [s for s in said() if s.startswith("new Home")], ["new Home ab", "new Home lost", "new Home correct horse"])
    check("it is asked no more", lambda: state()["letters"], None)
    choose("Home"), press(enter)
    check("again: disconnect", lambda: row("Home"), dict(text="Home", right="known, 80%", on=False, dim=False))
    press(enter)
    check("once more, which takes a moment", lambda: "connecting" in row("Home")["right"])
    press(enter)
    check("not after all", lambda: "connecting" in row("Home")["right"], False)
    stays("which is no wrong password", lambda: (note(), state()["letters"]), (None, None))
    check("and it stays known", lambda: row("Home")["right"], "known, 80%")
    # (Another one instead: the first did not fail either.)
    press(enter)
    check("and again", lambda: "connecting" in row("Home")["right"])
    choose("Café"), press(enter)
    check("another one instead", lambda: row("Café")["on"], True)
    stays("asks nothing about the first", lambda: (note(), state()["letters"]), (None, None))
    press(enter)
    check("off again", lambda: row("Café")["on"], False)
    choose("Home"), press(delete)
    check("Delete forgets it", lambda: row("Home")["right"], "80%")
    choose("Hidden network"), press(enter)
    check("a hidden one: its name", lambda: state()["letters"], 0)
    press(46), press(enter)   # c
    check("it says so", note, "looking for c")
    oblong("set", 'lists { timeout "1s"; }')
    stays("it is looked for, for longer than a list stays", note, "looking for c", 1.3)
    oblong("reload")
    check("nobody is called that", lambda: "does not answer" in (note() or "") and state()["letters"] == 0)
    press(ESC), choose("Hidden network"), press(enter)
    check("again", lambda: state()["letters"], 0)
    key(42, True), press(46), key(42, False)
    for c in (18, 38, 38, 30, 19):   # Cellar
        press(c)
    check("it is typed", lambda: state()["letters"], 6)
    picture("hidden")
    press(enter)
    check("called", lambda: "call Cellar" in said())
    check("it answers: its password", lambda: "Cellar" in rows() and state()["letters"] == 0)
    for c in (46, 24, 19, 19, 18, 46, 20, 57, 35, 24, 19, 31, 18, 28):   # correct horse
        press(c)
    check("and it is on", lambda: ((row("Cellar") or {}).get("on"), "as hidden" in said(), "new Cellar correct horse" in said()), (True, True, True))
    choose("Cellar"), press(enter), press(delete)
    check("away with it", lambda: "forget Cellar" in said())
    # A network that wants more than a password.
    written = lambda text: subprocess.run(["xdotool", "type", text], env=env, check=True)
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    choose("School"), press(enter)
    check("a school: who you are", lambda: (state()["title"], state()["letters"]), ("School", 0))
    written("ann@uni.example"), press(enter)
    check("then the password", lambda: (row("User name")["right"], state()["letters"]), ("ann@uni.example", 0))
    written("nope"), press(enter)
    check("the server is that of the name", lambda: (row("Name of the server")["right"], row("Password")["right"], chosen()), ("uni.example", "typed", "Connect"))
    picture("school")
    press(enter)
    check("wrong: all of it can be made right", lambda: ((note() or "")[:28], state()["title"], row("User name") and row("User name")["right"]), ("School: it did not connect: ", "School", "ann@uni.example"))
    choose("Password"), press(enter)
    check("another one", lambda: state()["letters"], 0)
    written("correct horse"), press(enter)
    choose("Any server: not safe"), press(enter)
    check("it says what that means", lambda: "can get your password" in (note() or "") and not row("Name of the server"))
    picture("school-unsafe")
    choose("One with this certificate"), press(enter), written("/nowhere.pem"), press(enter)
    check("a certificate", lambda: row("One with this certificate")["right"], "/nowhere.pem")
    press(enter)
    check("that is not there", note, "there is no file /nowhere.pem")
    choose("A server that the system trusts"), press(enter)
    choose("How it is sent"), press(enter)
    check("another way", lambda: row("How it is sent")["right"], "TTLS, PAP")
    choose("Connect"), press(enter)
    check("in", lambda: (row("School") or {}).get("on"), True)
    check("with what it was told", lambda: [s for s in said() if s.startswith("login")], ["login ann@uni.example nope mschapv2 uni.example system=true file=false", "login ann@uni.example correct horse pap uni.example system=true file=false"])
    choose("School"), press(enter)
    check("off", lambda: row("School")["on"], False)
    press(delete)
    check("forgotten", lambda: row("School")["right"], "50%")
    press(enter)
    check("and what was typed too", lambda: row("User name") and row("User name")["right"], "to be typed")
    press(ESC), press(ESC)
    check("Escape goes back to the networks", lambda: (state()["title"], chosen()), ("Network", "School"))
    # (The list is in the middle of the screen, and there the pointer is. It gets higher and lower under it.)
    move(W / 2 + 1, H / 2 + 20), move(W / 2, H / 2 + 20)
    choose("Wi-Fi"), key(enter, True)
    check("off", lambda: (row("Wi-Fi")["on"], "wifi false" in said()), (False, True))
    time.sleep(1.2), key(enter, False)
    check("not on and off while the key is held", lambda: [s for s in said() if s.startswith("wifi")], ["wifi false"])
    stays("a pointer that lies still chooses nothing", chosen, "Wi-Fi", 0.3)
    move(W / 2, H / 2 + 21)
    check("one that moves does", lambda: chosen() != "Wi-Fi")
    oblong("network")
    check("the same command closes it", state, None)

    oblong("bluetooth")
    check("devices", rows, ["Bluetooth", None, "Trackpad", None, "Headphones"])
    check("a battery", lambda: row("Trackpad")["right"], "9%")
    check("it searches", lambda: "search" in said())
    choose("Trackpad"), press(enter)
    check("a known one", lambda: row("Trackpad")["on"], True)
    check("nearly empty: in the bar", lambda: "Trackpad 9%" in bar())
    choose("Headphones"), press(enter)
    check("a new one asks", lambda: "001234" in (note() or ""))
    picture("bluetooth")
    press(ESC)
    check("no", lambda: "refused" in said())
    press(ESC)
    check("closed again", state, None)
    # One that nobody here began, while somebody is typing.
    subprocess.Popen(["busctl", "--system", "call", "org.bluez", "/org/bluez/hci0/dev_2", "org.bluez.Device1", "Pair"], env=env,
                     stderr=subprocess.DEVNULL)
    check("a device asks by itself", lambda: "001234" in (note() or ""))
    press(K2), press(enter), press(enter)
    stays("Enter is no answer while somebody types", lambda: ("paired" in said(), "001234" in (note() or "")), (False, True))
    press(ESC)
    check("no: and it goes away", lambda: (said().count("refused"), state()), (2, None))
    oblong("bluetooth")
    check("there it is", lambda: row("Headphones") is not None)
    choose("Headphones"), press(enter)
    check("once more", lambda: "001234" in (note() or ""))
    press(enter)
    check("yes", lambda: row("Headphones")["on"], True)
    check("paired first", lambda: said().index("paired") < said().index("connect Headphones"))
    press(delete)
    check("Delete removes it", lambda: row("Headphones") is None and "remove" in said())
    # BlueZ is started again, and everything it was told is gone.
    searched = said().count("search")
    pretend.stdin.write(b"restart bluetooth\n"), pretend.stdin.flush()
    check("another BlueZ: it is told to search again", lambda: said().count("search") > searched)
    if state() is None:
        oblong("bluetooth")
    choose("Headphones"), press(enter)
    check("and it asks us", lambda: "001234" in (note() or ""))
    pretend.stdin.write(b"restart bluetooth\n"), pretend.stdin.flush()
    check("which nobody waits for when it is started again", lambda: "001234" in (note() or ""), False)
    if state() is None:
        oblong("bluetooth")
    check("the list is still right", lambda: row("Headphones") is not None)
    press(ESC)
    check("closed: it searches no more", lambda: "search no more" in said())
    pretend.stdin.write(b"break vpn\n"), pretend.stdin.flush()
    oblong("network"), choose("Work"), press(enter)
    check("a tunnel without its password", lambda: "nmcli --ask" in (note() or ""))
    choose("Home"), press(enter)
    check("a password again", lambda: (state() or {}).get("letters"), 0)
    for c in (34, 24, 49, 18, 28):   # gone
        press(c)
    check("the stick is pulled out meanwhile", lambda: "device is gone" in (note() or ""))
    press(ESC)
    check("closed, before the next one opens", state, None)
    oblong("controls")
    labels = lambda: [r["label"] for r in panels("controls")[0]["rows"]]
    check("the controls have both", lambda: {"Network", "Bluetooth"} <= set(labels()))
    picture("controls-more")
    move(300, 600), click(300, 600)
    started[-2].kill()   # the pretend programs
    check("the programs end: gone from the bar", lambda: set(bar()) & {"Radio", "Mail", "Trackpad 9%"}, set())
    check("no NetworkManager: it says so", lambda: "NetworkManager" in oblong("network").stderr)


def private():
    """Who sees the screen does not see the notifications, unless that is wanted."""
    def bus():
        spawn(["dbus-daemon", "--session", "--nofork", "--print-address", f"--address=unix:path={DIR}/run/bus"], stdout=log)
        env.update(DBUS_SESSION_BUS_ADDRESS=f"unix:path={DIR}/run/bus")
        poll(lambda: os.path.exists(DIR + "/run/bus"))
    start('notifications { timeout "2m"; urgent-timeout "5m"; }', before=bus)
    # (uwc fades what comes: a picture would have half of it.)
    uwc('rule { match namespace="oblong-*"; layer-ms 0; }')
    poll(lambda: subprocess.run(["notify-send", "-u", "critical", "Secret"], env=env, capture_output=True, timeout=TIMEOUT).returncode == 0)
    at, back = (W - 12 - 3, 28 + 10 + 4), (0x40, 0x60, 0x40)
    check("it is on the screen", lambda: px(*at), BLACK)
    folder = DIR + "/Pictures/Screenshots"
    def in_picture(n):
        oblong("screenshot", "screen")
        def last():
            try:
                names = sorted(os.listdir(folder), key=lambda f: os.stat(f"{folder}/{f}").st_mtime_ns)
                with Image.open(f"{folder}/{names[n - 1]}") as im:
                    return im.convert("RGB").getpixel(at)
            except (OSError, IndexError):
                return None
        return poll(last)
    count = iter(range(1, 1000))
    check("not in a picture", lambda: in_picture(next(count)), back)
    check("still on the screen", lambda: px(*at), BLACK)
    oblong("set", "notifications { private false; }")
    check("in a picture when that is wanted", lambda: in_picture(next(count)), BLACK)
    oblong("set", "notifications { private true; }")
    check("and not again", lambda: in_picture(next(count)), back)
    # uwc forgets such rules when it reads its config again.
    rev = uwc("state")["config_rev"]
    uwc("reload")
    check("uwc has read its config again", lambda: uwc("state")["config_rev"] > rev)
    check("nor after that", lambda: in_picture(next(count)), back)


def shots():
    """Screenshots: of a part, a window and all of it; and with a monitor that is turned."""
    start('bar { show "hold-mod"; }')
    window("One", 100, 100, 300, 200)
    check("a window", lambda: px(200, 200), (0x88, 0x44, 0x22))
    folder = DIR + "/Pictures/Screenshots"
    # (The oldest first; two in a second have names that sort otherwise.)
    when = lambda f: os.stat(f"{folder}/{f}").st_mtime_ns
    names = lambda: sorted((f for f in os.listdir(folder) if f.endswith(".png")), key=when) if os.path.isdir(folder) else []
    def taken(n):
        """The n-th picture, when it is there."""
        poll(lambda: len(names()) == n)
        def load():
            try:
                with Image.open(f"{folder}/{names()[n - 1]}") as im:
                    return im.convert("RGB")
            except (OSError, IndexError):
                return None
        return poll(load) or sys.exit(f"FAIL there is no picture {n}: {names()}, {panels('shot')}")
    # (uwc fades what goes: the next picture would have it.)
    uwc("rule { match namespace=\"oblong-*\"; layer-ms 0 }")
    BACK, WINDOW = (0x40, 0x60, 0x40), (0x88, 0x44, 0x22)
    half = lambda c: tuple(v // 2 for v in c)
    press = lambda c: (key(c, True), key(c, False))
    move(900, 600)
    check("the window is where it will be", lambda: (px(98, 200) == WINDOW, px(103, 200) == BACK), (False, False))
    oblong("screenshot")
    check("it covers the screen", choosing)
    move(905, 600)
    check("beside a window: all of it", lambda: (px(600, 50), px(200, 200)), (BACK, WINDOW))
    move(200, 200)
    check("on a window: that is what stays bright", lambda: (px(600, 50), px(250, 250)), (half(BACK), WINDOW))
    picture("shot-window")
    click(200, 200)
    im = taken(1)
    check("the picture is the window", lambda: (im.size, im.getpixel((150, 100)), im.getpixel((1, 100)) != BACK), ((300, 200), WINDOW, True))
    check("it says so", lambda: len(panels("message")), 1)
    check("the screen goes on", lambda: (panels("shot"), px(600, 50)), ([], BACK))
    oblong("screenshot")
    check("again", choosing)
    move(50, 50)
    subprocess.run(["xdotool", "mousedown", "1"], env=env)
    move(120, 140)
    check("a part, while it is drawn", lambda: (px(60, 60), px(110, 130), px(140, 160)), (BACK, WINDOW, half(WINDOW)))
    picture("shot-part")
    subprocess.run(["xdotool", "mouseup", "1"], env=env)
    im = taken(2)
    check("is what was drawn", lambda: (im.size, im.getpixel((5, 5)), im.getpixel((65, 85))), ((70, 90), BACK, WINDOW))
    poll(lambda: "oblong-screenshot" not in str(uwc("state")["keyboard_focus"]))
    oblong("screenshot")
    check("a third time", lambda: px(600, 700), half(BACK))
    # (Not the one before, which may still be on the screen: Escape would go elsewhere.)
    poll(lambda: "oblong-screenshot" in str(uwc("state")["keyboard_focus"]))
    press(ESC)
    check("Escape", lambda: (panels("shot"), len(names())), ([], 2))
    oblong("screenshot", "screen")
    im = taken(3)
    check("the screen, at once", lambda: (im.size, im.getpixel((600, 700))), ((W, H), BACK))
    oblong("screenshot", "window")
    im = taken(4)
    check("the window, at once", lambda: (im.size, im.getpixel((150, 100))), ((300, 200), WINDOW))
    uwc("zoom 0.5")
    check("zoomed out, the window is smaller", lambda: px(350, 250), BACK)
    time.sleep(0.3)   # (until oblong has heard of it, which nothing shows)
    oblong("screenshot", "window")
    im = taken(5)
    check("zoomed out", lambda: (im.size, im.getpixel((75, 50))), ((150, 100), WINDOW))
    uwc("zoom 1")
    r = oblong("set", 'screenshot { save false; copy false; }')
    oblong("screenshot", "screen")
    stays("not saved when the config says so", lambda: len(names()), 5)
    # A monitor that is turned: grim knows how, so the two pictures are the same.
    oblong("set", 'screenshot { save true; copy false; }')
    for turn in ("90", "180", "270", "flipped", "flipped-90", "flipped-180", "flipped-270"):
        subprocess.run(["wlr-randr", "--output", "winit", "--transform", turn], env=env, timeout=TIMEOUT)
        check(f"turned: {turn}", lambda: [uwc("state")["monitors"][0][k] for k in ("width", "height")], [H, W] if "90" in turn or "270" in turn else [W, H])
        poll(lambda: not panels("message"))
        subprocess.run(["grim", DIR + "/grim.png"], env=env, timeout=TIMEOUT)
        n = len(names()) + 1
        oblong("screenshot", "screen")
        im = taken(n)
        def off():
            with Image.open(DIR + "/grim.png") as g:
                g = g.convert("RGB")
            return g.size, im.size, [b for b in [ImageChops.difference(g, im).getbbox() if g.size == im.size else 0] if b]
        check("the same as grim's", lambda: (off()[0] == im.size, off()[2]), (True, []))


def marks():
    """Drawing on a screenshot before it is saved."""
    start('bar { show "hold-mod"; }\nscreenshot { draw-program "own"; mark-color "#ff0000"; mark-width 4; }\ncolors { background "#010203"; }')
    uwc("rule { match namespace=\"oblong-*\"; layer-ms 0 }")
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    window("One", 100, 100, 300, 200)
    BACK, WINDOW, RED, GONE = (0x40, 0x60, 0x40), (0x88, 0x44, 0x22), (255, 0, 0), (1, 2, 3)
    half = lambda c: tuple(v // 2 for v in c)
    check("a window", lambda: px(200, 200), WINDOW)
    folder = DIR + "/Pictures/Screenshots"
    names = lambda: [f for f in os.listdir(folder) if f.endswith(".png")] if os.path.isdir(folder) else []
    press = lambda *names: subprocess.run(["xdotool", "key", *names], env=env, check=True)
    ready = lambda: poll(lambda: "oblong-screenshot" in str(uwc("state")["keyboard_focus"]))
    def drag(a, b, hold=None):
        move(*a)
        subprocess.run(["xdotool", "mousedown", "1"], env=env)
        move((a[0] + b[0]) // 2, (a[1] + b[1]) // 2), move(*b)
        hold and hold()
        subprocess.run(["xdotool", "mouseup", "1"], env=env)
    def taken():
        poll(lambda: len(names()) == 1)
        with Image.open(f"{folder}/{names()[0]}") as im:
            im = im.convert("RGB")
        os.remove(f"{folder}/{names()[0]}")
        return im
    move(900, 600)
    oblong("screenshot")
    check("the choice", lambda: px(200, 200), WINDOW)
    ready()
    press("e")
    drag((50, 50), (450, 350))
    check("with E it is not taken, but stays", lambda: (px(60, 60), px(600, 200), names()), (BACK, half(BACK), []))
    drag((110, 110), (200, 200), lambda: check("a box, while it is drawn", lambda: (px(111, 150), px(150, 150)), (RED, WINDOW)))
    press("r")
    drag((300, 150), (350, 200))
    check("a part that is hidden", lambda: px(325, 175), GONE)
    press("a")
    drag((220, 280), (280, 280))
    check("an arrow", lambda: px(240, 280), RED)
    press("t"), click(220, 120)
    subprocess.run(["xdotool", "type", "Hi bart"], env=env, check=True)
    red = lambda im, box: sum(c == RED for c in im.crop(box).getdata())
    check("text, where the letters are no tools", lambda: red(shot(), (220, 100, 300, 140)) > 20)
    press("Return")
    picture("marks")
    press("z")
    check("undone", lambda: red(shot(), (220, 100, 300, 140)), 0)
    press("c")
    drag((105, 105), (600, 340))
    check("cropped", lambda: (px(60, 60), px(440, 330)), (half(BACK), BACK))
    oblong("screenshot")
    stays("the key again does not throw it away", lambda: (len(panels("shot")), px(325, 175)), (1, GONE), 0.3)
    press("Return")
    im = taken()
    at = lambda x, y: im.getpixel((x - 105, y - 105))
    check("saved as it was", lambda: (im.size, at(111, 150), at(150, 150), at(325, 175), at(240, 280)), ((345, 235), RED, WINDOW, GONE, RED))
    check("nothing of what was hidden is left", lambda: set(im.crop((196, 46, 244, 94)).getdata()), {GONE})
    check("the screen goes on", lambda: panels("shot"), [])
    check("it is copied", lambda: "image/png" in subprocess.run(["wl-paste", "-l"], env=env, capture_output=True, text=True).stdout)
    oblong("screenshot", "window", "edit")
    check("a window, at once", lambda: (px(200, 200), px(60, 60)), (WINDOW, half(BACK)))
    ready()
    press("Escape")
    check("Escape: nothing", lambda: (panels("shot"), names()), ([], []))
    oblong("screenshot", "screen", "edit")
    check("the screen", choosing)
    ready()
    drag((600, 400), (700, 500))
    check("a box on it", lambda: px(601, 450), RED)
    picture("marks-screen")
    press("Return")
    check("all of it", lambda: taken().size, (W, H))


def drawing():
    """Drawing on a screenshot in another program: one that pretends to be teken, and teken itself if it is there."""
    real = shutil.which("teken")
    def fake():
        os.mkdir(DIR + "/bin")
        write("bin/teken", '#!/bin/sh\nprintf "%s\\n" "$@" > $HOME/told\ncat > $HOME/got.png\nwhile [ ! -e $HOME/go ]; do sleep 0.03; done\n. $HOME/go\n')
        os.chmod(DIR + "/bin/teken", 0o755)
        env["PATH"] = DIR + "/bin:" + env["PATH"]
    start('bar { show "hold-mod"; }\nscreenshot { mark-color "#ff0000"; mark-width 4; }\ncolors { background "#010203"; }', before=fake)
    uwc("rule { match namespace=\"oblong-*\"; layer-ms 0 }")
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    window("One", 100, 100, 300, 200)
    check("a window", lambda: px(200, 200), (0x88, 0x44, 0x22))
    folder = DIR + "/Pictures/Screenshots"
    names = lambda: os.listdir(folder) if os.path.isdir(folder) else []
    kinds = lambda: subprocess.run(["wl-paste", "-l"], env=env, capture_output=True, text=True).stdout
    def got():
        """What the program was given, when it is all there."""
        with Image.open(DIR + "/got.png") as im:
            return im.size, im.convert("RGB").getpixel((im.width // 2, im.height // 2))
    def safely(fn):
        try:
            return fn()
        except OSError:
            return None
    def ends(how):
        """The program goes on, and does this."""
        write("go.new", how)
        os.rename(DIR + "/go.new", DIR + "/go")
    def again():
        for f in ("go", "got.png", "told"):
            os.path.exists(f"{DIR}/{f}") and os.remove(f"{DIR}/{f}")
        poll(lambda: not panels("message"))
    oblong("screenshot")
    check("the choice", choosing)
    subprocess.run(["xdotool", "key", "e"], env=env, check=True)
    click(200, 200)
    check("the program gets the window", lambda: safely(got), ((300, 200), (0x88, 0x44, 0x22)))
    told = open(DIR + "/told").read().split("\n")
    check("with our colors and sizes", lambda: [w in told for w in ("background = #010203", "mark = #ff0000", "width = 4", "text-size = 20")], [True] * 4)
    check("the screen goes on", lambda: panels("shot"), [])
    stays("nothing is saved or copied yet", lambda: (names(), "image/png" in kinds()), ([], False), 0.3)
    oblong("screenshot")
    check("another one can be taken meanwhile", choosing)
    subprocess.run(["xdotool", "key", "Escape"], env=env, check=True)
    Image.new("RGB", (20, 10), (1, 2, 3)).save(DIR + "/drawn.png")
    ends("cat $HOME/drawn.png")
    check("what comes back is saved", lambda: len(names()), 1)
    check("as it is", lambda: open(f"{folder}/{names()[0]}", "rb").read() == open(DIR + "/drawn.png", "rb").read())
    check("and copied", lambda: "image/png" in kinds())
    check("it says so", lambda: len(panels("message")), 1)
    again()
    oblong("screenshot", "window", "edit")
    check("the window, at once", lambda: (safely(got) or [0])[0], (300, 200))
    ends("exit 1")
    stays("closed: nothing", lambda: (len(names()), panels("message")), (1, []), 0.3)
    again()
    oblong("screenshot", "screen", "edit")
    check("the screen", lambda: (safely(got) or [0])[0], (W, H))
    ends("echo broken >&2; exit 1")
    check("one that fails is heard", lambda: (len(panels("message")), len(names())), (1, 1))
    if not real:
        return print("  --   no teken: not tried")
    os.remove(DIR + "/bin/teken")
    os.symlink(real, DIR + "/bin/teken")
    oblong("screenshot", "screen", "edit")
    teken = lambda: next((w for w in uwc("state")["windows"] if w["app_id"] == "teken" and w["focused"] and w["width"]), None)
    poll(teken)
    settled(lambda: shot().tobytes())
    w = teken()
    subprocess.run(["xdotool", "key", "r"], env=env, check=True)
    x, y = w["x"] + w["width"] / 2, w["y"] + w["height"] / 2
    move(x - 50, y - 50)
    subprocess.run(["xdotool", "mousedown", "1"], env=env)
    move(x, y), move(x + 50, y + 50)
    subprocess.run(["xdotool", "mouseup", "1"], env=env)
    settled(lambda: shot().tobytes())
    picture("drawing")
    subprocess.run(["xdotool", "key", "Return"], env=env, check=True)
    check("by teken", lambda: len(names()), 2)
    with Image.open(max((f"{folder}/{n}" for n in names()), key=os.path.getsize)) as im:
        check("all of it, with a part that is gone", lambda: (im.size, any(c == (0, 0, 0) for _, c in im.convert("RGB").getcolors(1 << 24))), ((W, H), True))
    check("it is closed", teken, None)


def reading():
    """The text in a part of the screen: by a command, and by tesseract if it is there."""
    start('screenshot { text-program "cat > $HOME/part.png; echo; echo one; echo two"; }')
    window("One", 100, 100, 300, 200)
    check("a window", lambda: px(200, 200), (0x88, 0x44, 0x22))
    copied = lambda: (json.loads(oblong("state").stdout)["list"] or {}).get("rows", [{}])[0].get("text")
    check("it answers", lambda: oblong("screenshot", "text").returncode, 0)
    check("a part to choose", choosing)
    move(200, 200)
    click(200, 200)
    check("it says what it copied", lambda: len(panels("message")), 1)
    check("the command got the window", lambda: Image.open(DIR + "/part.png").size, (300, 200))
    oblong("clipboard")
    check("the text is in the clipboard", copied, "one")
    oblong("clipboard")
    check("no picture was saved", lambda: os.path.exists(DIR + "/Pictures"), False)
    if not shutil.which("tesseract") or "eng" not in subprocess.run(["tesseract", "--list-langs"], capture_output=True, text=True).stdout:
        return print("  --   no tesseract: not tried")
    # Its own launcher is something to read: light on dark.
    write("config/oblong/config.kdl", "")
    # (Now, and not while something is typed: the panels are made again.)
    oblong("reload")
    uwc("rule { match namespace=\"oblong-*\"; layer-ms 0 }")
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    oblong("launcher")
    poll(lambda: "oblong-launcher" in str(uwc("state")["keyboard_focus"]))
    subprocess.run(["xdotool", "type", "note Hello from oblong"], env=env)
    check("something to read", lambda: panels("launcher")[0]["typed"], "note Hello from oblong")
    # (What it says it has is not on the screen yet.)
    settled(lambda: shot().crop((W // 2 - 295, 250, W // 2 + 295, 420)).tobytes())
    picture("reading")
    oblong("screenshot", "text")
    check("again", choosing)
    move(W // 2 - 295, 250)
    subprocess.run(["xdotool", "mousedown", "1"], env=env)
    move(W // 2 + 295, 420)
    subprocess.run(["xdotool", "mouseup", "1"], env=env)
    check("read", lambda: panels("shot"), [])
    poll(lambda: len(panels("message")) == 1)
    oblong("clipboard")
    check("by tesseract", lambda: "Hello from oblong" in (copied() or ""))


def reminders():
    """Said at their time, also when oblong did not run then."""
    start('timer { sound false; }')
    said = lambda: [(n["app"], n["summary"]) for n in json.loads(oblong("state").stdout)["notifications"]]
    check("none", lambda: oblong("remind").stdout, "")
    check("one that is no time", lambda: "when and what" in oblong("remind", "call mom").stderr)
    oblong("remind", "tomorrow", "9:00", "take the bins out"), oblong("remind", "2s", "tea")
    check("they are listed", lambda: [l.split(" ", 1)[1] for l in oblong("remind").stdout.splitlines()][-1], "09:00 take the bins out")
    check("said when it is time", said, [("Reminder", "tea")])
    check("and only then", lambda: len(oblong("remind").stdout.splitlines()), 1)
    picture("reminder")
    started[-1].kill(), started[-1].wait()
    with open(DIR + "/state/oblong/reminders", "a") as f:
        f.write(f"{int(time.time() * 1000) - 3600_000} call mom\n")
    spawn([OBLONG], env={k: v for k, v in env.items() if k != "DISPLAY"})
    poll(lambda: oblong("state").returncode == 0)
    check("missed ones are said at the start", lambda: ("Reminder", "call mom") in said())
    check("once", lambda: "call mom" in open(DIR + "/state/oblong/reminders").read(), False)
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    l = lambda: (panels("launcher") or [{}])[0]
    def ask(text):
        oblong("launcher")
        poll(lambda: "oblong-launcher" in str(uwc("state")["keyboard_focus"]))
        subprocess.run(["xdotool", "type", text], env=env)
    ask("remind tomorrow 18:05 cook")
    check("in the launcher", lambda: l().get("chosen"), "tomorrow 18:05  cook")
    subprocess.run(["xdotool", "key", "Return"], env=env)
    check("it is there", lambda: oblong("remind").stdout, "tomorrow 09:00 take the bins out\ntomorrow 18:05 cook\n")
    ask("remind")
    check("found again", lambda: sorted(l().get("applications", [])), ["cook", "take the bins out"])
    poll(lambda: l().get("chosen") == "cook")
    gone = l().get("chosen")
    subprocess.run(["xdotool", "key", "Delete"], env=env)
    check("Delete: away with it", lambda: gone not in oblong("remind").stdout and len(oblong("remind").stdout.splitlines()) == 1)
    oblong("remind", "stop")
    check("the last one too", lambda: oblong("remind").stdout, "")


def rules():
    """What is always so for a program, in uwc's config."""
    start("")
    config = lambda: open(DIR + "/uwc.kdl").read()
    was = config()
    l = lambda: json.loads(oblong("state").stdout)["list"] or {}
    names = lambda: [r["text"] for r in l().get("rows", []) if r and "text" in r]
    on = lambda: [r["text"] for r in l().get("rows", []) if r and r.get("on")]
    press = lambda c: (key(c, True), key(c, False))
    def choose(text):
        for _ in range(25):
            if (lambda s: s["rows"][s["at"]]["text"])(l()) == text:
                break
            press(108)
        press(28)
    check("no window", lambda: (oblong("rules").returncode, l().get("note")), (0, "no window is open"))
    oblong("rules")
    window("One", 100, 100, 300, 200)
    oblong("rules")
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    check("its program", names, ["uwc.paint"])
    press(28)
    check("what can be so", lambda: (l().get("title"), names()[:3], on()), ("uwc.paint", ["< Programs", "Opens on the tag that shows", "Opens on tag 1"], ["Opens on the tag that shows"]))
    picture("rules")
    choose("Opens on tag 3")
    check("on a tag", on, ["Opens on tag 3"])
    choose("Over the other windows")
    check("over the others", on, ["Opens on tag 3", "Over the other windows"])
    check("in uwc's config", lambda: config(), was + '\nrule {\n    match app-id="uwc.paint"\n    open {\n        tag 3\n        above true\n    }\n}\n')
    press(105)  # left
    check("back to the programs", names, ["uwc.paint"])
    press(1)
    check("uwc has read it", lambda: uwc("rules")["file"], 1)
    i = window("Two", 100, 100, 300, 200)
    check("a new window is like that", lambda: next((w["tags"], w["above"]) for w in uwc("state")["windows"] if w["id"] == i), (4, True))
    oblong("rules")
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    press(28)
    check("the list says so", on, ["Opens on tag 3", "Over the other windows"])
    choose("Over the other windows")
    check("off", on, ["Opens on tag 3"])
    press(102), press(108)
    choose("Opens on the tag that shows")
    check("nothing is left of it", config, was)


def presets():
    """The windows that are open, saved and brought back."""
    paint = next(p for p in (os.path.join(os.path.dirname(UWC), d) for d in ("examples/paint", "../debug/examples/paint")) if os.path.exists(p))
    def files():
        os.makedirs(DIR + "/data/applications")
        write("data/applications/uwc.paint.desktop", f"[Desktop Entry]\nType=Application\nName=Paint\nExec={os.path.abspath(paint)} One 300 200 884422\n")
        env.update(XDG_DATA_HOME=DIR + "/data", XDG_DATA_DIRS=DIR + "/none")
    start("", before=files)
    at = lambda title: next(((w["x"], w["y"], w["width"], w["height"], w["tags"], w["pinned"]) for w in uwc("state")["windows"] if w["title"] == title), None)
    check("nothing to save", lambda: oblong("preset", "save", "x").returncode, 1)
    one = window("One", 100, 120, 300, 200)
    first = started[-1]
    two = window("Two", 600, 300, 200, 150)
    uwc(f"pin {two}")   # (which puts it on every tag)
    check("they are there", lambda: (at("One"), at("Two")), ((100, 120, 300, 200, 1, False), (600, 300, 200, 150, 511, True)))
    uwc("zone set 1 2000 0 800 600 the mail"), uwc("bookmark set 2 3 50 60 0.5"), uwc("panto 40 30 0.8")
    view = lambda: (v := uwc("state")["monitors"][0]["viewport"], [v["x"], v["y"], round(v["zoom"], 3)])[1]
    places = lambda: ([z["name"] for z in uwc("state")["zones"]], [b["n"] for b in uwc("state")["monitors"][0]["tags"][1]["bookmarks"]])
    check("places on the canvas", lambda: (view(), places()), ([40, 30, 0.8], (["the mail"], [3])))
    was = settled(lambda: (at("One"), at("Two")))
    check("saved", lambda: oblong("preset", "save", "my work").returncode, 0)
    check("listed", lambda: oblong("preset").stdout, "my work (2)\n")
    first.kill(), first.wait()
    uwc(f"unpin {two}"), uwc(f"send {two} 5"), uwc(f"move {two} 10 10")
    uwc("zone remove the mail"), uwc("bookmark set 2 3 0 0 1"), uwc("panto 0 0 1")
    check("all is different", lambda: (at("One"), at("Two")), (None, (10, 10, 200, 150, 16, False)))
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    oblong("launcher")
    poll(lambda: "oblong-launcher" in str(uwc("state")["keyboard_focus"]))
    subprocess.run(["xdotool", "type", "my work"], env=env)
    check("found by its name", lambda: panels("launcher")[0]["chosen"], "my work")
    picture("preset")
    subprocess.run(["xdotool", "key", "Return"], env=env)
    check("the one that is open goes back", lambda: at("Two"), was[1])
    check("the other one is started, and put where it was", lambda: at("One"), was[0])
    check("the places are back too", places, (["the mail"], [3]))
    check("and what a bookmark shows", lambda: uwc("state")["monitors"][0]["tags"][1]["bookmarks"][0], {"n": 3, "x": 50, "y": 60, "zoom": 0.5})
    check("the screen shows what it did", view, [40, 30, 0.8])
    stays("and goes on with it", view, [40, 30, 0.8])
    check("one that is not there", lambda: "no preset" in oblong("preset", "play").stderr)
    check("forgotten", lambda: (oblong("preset", "forget", "my work").returncode, oblong("preset").stdout), (0, ""))
    # From the map: S saves, P is the list.
    press = lambda *names: subprocess.run(["xdotool", "key", *names], env=env, check=True)
    oblong("canvas")
    check("the map", lambda: "oblong-canvas" in str(uwc("state")["keyboard_focus"]))
    press("s")
    check("it asks for a name", lambda: json.loads(oblong("state").stdout)["map"]["naming"], "")
    subprocess.run(["xdotool", "type", "play"], env=env)
    check("typed", lambda: json.loads(oblong("state").stdout)["map"]["naming"], "play")
    picture("preset-name")
    press("Return")
    check("saved from the map", lambda: oblong("preset").stdout, "play (2)\n")
    press("p")
    rows = lambda: [r["text"] for r in (json.loads(oblong("state").stdout)["list"] or {"rows": []})["rows"]]
    # (When the keys go to it: before that they are still for the map.)
    listed = lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]) and rows()
    check("the list of them", listed, ["play"])
    picture("preset-list")
    uwc("panto 0 0 1")
    check("somewhere else", view, [0, 0, 1])
    press("Return")
    check("Enter brings it back", lambda: (rows(), view()), ([], [40, 30, 0.8]))
    oblong("canvas")
    check("the map again", lambda: "oblong-canvas" in str(uwc("state")["keyboard_focus"]))
    press("p")
    check("the list again", listed, ["play"])
    press("Delete")
    check("Delete forgets it", lambda: (rows(), oblong("preset").stdout), ([], ""))
    press("Escape")
    # (It was started by oblong, so nobody else ends it.)
    uwc(f"close {next(w['id'] for w in uwc('state')['windows'] if w['title'] == 'One')}")


def choose():
    """`oblong choose` for scripts, and `oblong share`, which the portal asks what a program may see."""
    start()
    state = lambda: json.loads(oblong("state").stdout)["list"]
    rows = lambda: [r["text"] for r in (state() or {"rows": []})["rows"]]
    press = lambda c: (key(c, True), key(c, False))
    down, enter = 108, 28
    def ask(lines, *command):
        """And the list has the keyboard."""
        p = spawn([OBLONG, *command], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        p.stdin.write(lines.encode()), p.stdin.close()
        poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
        return p
    def said(p):
        p.wait(TIMEOUT)
        p.said = getattr(p, "said", None) or p.stdout.read().decode()
        return p.said, p.returncode
    p = ask("one\ntwo words\n\nthree\n", "choose", "Which one")
    check("the lines, and what they are", lambda: (state()["title"], rows()), ("Which one", ["one", "two words", "three"]))
    press(down), press(enter)
    check("Enter chooses, at once", lambda: said(p), ("two words\n", 0))
    check("and it closes", state, None)
    p = ask("one\ntwo\nthree\n", "choose")
    press(20), press(35)   # "th"
    check("type to find it", rows, ["three"])
    press(enter)
    check("that one", lambda: said(p), ("three\n", 0))
    p = ask("one\n", "choose")
    press(ESC)
    check("Escape: nothing", lambda: said(p), ("", 1))
    p = ask("one\n", "choose")
    oblong("tray")
    check("another list instead: nothing", lambda: said(p), ("", 1))
    oblong("tray")
    p = subprocess.run([OBLONG, "choose"], env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=TIMEOUT)
    check("there has to be something", lambda: b"nothing to choose from" in p.stderr)

    window = "Window: Mail (2) \u00e9 (0123456789abcdef0123456789abcdef)"
    p = ask("Monitor: HEADLESS-1 uwc output\n" + window + "\nWindow:  (f00)\n", "share")
    press(enter)
    stays("somebody was typing: that is no yes", lambda: len(rows()), 3, 0.3)
    check("monitors and windows", rows, ["HEADLESS-1 uwc output", "Mail (2) \u00e9", "without a title"])
    check("which is which", lambda: [r["right"] for r in state()["rows"]], ["monitor", "window", "window"])
    picture("share")
    time.sleep(1)
    press(down), press(enter)
    check("the line as it was", lambda: said(p), (window + "\n", 0))
    # (As Chromium does when its own dialog is confirmed. The window may be called something else by then.)
    window = window.replace("Mail", "Mail, shared")
    p = ask("Monitor: HEADLESS-1 uwc output\nWindow: New (abc)\n" + window + "\n", "share")
    time.sleep(1)
    press(enter)
    check("asked again: Enter is the same window", lambda: said(p), (window + "\n", 0))


def clipboard():
    """What programs copy, in a list; and what stays when they end."""
    def opener():
        os.mkdir(DIR + "/bin")
        write("bin/xdg-open", '#!/bin/sh\necho "$@" > $HOME/opened\n')
        os.chmod(DIR + "/bin/xdg-open", 0o755)
        env["PATH"] = DIR + "/bin:" + env["PATH"]
    start(before=opener)
    program = started[-1]
    state = lambda: json.loads(oblong("state").stdout)["list"]
    rows = lambda: [r["text"] for r in (state() or {"rows": []})["rows"]]
    paste = lambda *a: subprocess.run(["wl-paste", "-n", *a], env=env, capture_output=True, timeout=TIMEOUT).stdout
    press = lambda c: (key(c, True), key(c, False))
    down, enter, delete, shift = 108, 28, 111, 42
    def open_():
        """And it has the keyboard."""
        oblong("clipboard")
        poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    def copy(data, *kind):
        """As a program that stays until something else is copied. Waits until oblong has it."""
        n = len(kept())
        p = spawn(["wl-copy", "-f", *kind], stdin=subprocess.PIPE)
        p.stdin.write(data), p.stdin.close()
        return p, n
    def kept():
        oblong("clipboard")
        r = rows()
        oblong("clipboard")
        return r
    oblong("clipboard")
    check("nothing yet", lambda: state()["note"], "nothing was copied yet")
    oblong("clipboard")
    copy(b"first line\nsecond")
    check("a text", kept, ["first line"])
    p, _ = copy("caf\u00e9".encode())
    check("another", kept, ["caf\u00e9", "first line"])
    p.kill(), p.wait()
    check("its program ends: it stays", lambda: paste().decode(), "caf\u00e9")
    im = Image.new("RGB", (40, 30), (255, 0, 0))
    im.save(DIR + "/red.png")
    red = open(DIR + "/red.png", "rb").read()
    copy(red, "-t", "image/png")
    check("a picture", kept, ["Picture", "caf\u00e9", "first line"])
    oblong("clipboard")
    check("with its size", lambda: state()["rows"][0]["right"], "40 x 30")
    check("it can be seen", lambda: seen((255, 0, 0)) >= 28 * 38)
    picture("clipboard")
    press(33), press(23)   # "fi"
    check("type to find it", rows, ["first line"])
    press(14)
    check("and back", lambda: len(rows()), 2)
    press(23)
    press(enter)
    check("Enter copies it again", lambda: (state(), paste().decode()), (None, "first line\nsecond"))
    check("it is the newest now", kept, ["first line", "Picture", "caf\u00e9"])
    open_()
    press(down), press(enter)
    check("the picture again", lambda: paste("-t", "image/png") == red)
    open_()
    press(down), press(delete)
    check("Delete forgets one", rows, ["Picture", "caf\u00e9"])
    key(shift, True), press(delete), key(shift, False)
    check("Shift+Delete all", rows, [])
    press(ESC)
    oblong("screenshot", "screen")
    check("a screenshot is copied too", lambda: paste("-t", "image/png")[:4], b"\x89PNG")
    open_()
    check("and in the list", rows, ["Picture"])
    key(shift, True), press(enter), key(shift, False)
    folder = DIR + "/Pictures/Screenshots"
    check("Shift+Enter saves a picture", lambda: [open(f"{folder}/{f}", "rb").read(4) for f in os.listdir(folder) if f.startswith("Picture")], [b"\x89PNG"])
    copy(b"https://a.example/b?c=d")
    check("an address", lambda: kept()[:1], ["https://a.example/b?c=d"])
    open_()
    key(shift, True), press(enter), key(shift, False)
    check("is opened", lambda: open(DIR + "/opened").read() if os.path.exists(DIR + "/opened") else None, "https://a.example/b?c=d\n")
    check("and the list is gone", state, None)
    copy(b"hunter2", "-t", "x-kde-passwordManagerHint")
    stays("no secrets", lambda: [r for r in kept() if "hunter2" in r], [])

    copy(b"keep me")
    check("one to keep", lambda: kept()[:1], ["keep me"])
    open_()
    press(106)  # right: pin it
    check("pinned: marked", lambda: state()["rows"][0].get("on"), True)
    press(ESC)
    poll(lambda: state() is None)
    copy(b"passing")
    check("it stays on top", lambda: kept()[:2], ["keep me", "passing"])
    open_()
    key(shift, True), press(delete), key(shift, False)
    check("not forgotten with the rest", rows, ["keep me"])
    press(ESC)
    program.kill(), program.wait()
    spawn([OBLONG], env={k: v for k, v in env.items() if k != "DISPLAY"})
    poll(lambda: oblong("state").returncode == 0)
    check("and still there when oblong is started again", lambda: kept()[:1], ["keep me"])
    open_()
    press(enter)
    check("to be copied", lambda: paste().decode(), "keep me")
    open_()
    press(delete)
    check("Delete forgets it", lambda: "keep me" not in rows())
    press(ESC)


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


def seen(color, box=None, off=40):
    """How many px of the screen have about this color."""
    im = shot() if box is None else shot().crop(box)
    return sum(n for n, c in im.getcolors(1 << 24) if all(abs(a - b) < off for a, b in zip(c, color)))


def lock():
    """The lock screen: nothing shows through it, a wrong password is wrong, and a crash does not open it. (The right
    password is typed in nix/test.nix: this must not ask for yours.)"""
    start('lock { screen-off "never"; }')
    window("Secret", 100, 100, 300, 200)
    # (Not so near that the edges of red letters are it.)
    paint = lambda: seen((0x88, 0x44, 0x22), off=12)
    check("a window", lambda: paint() > 20000)
    again = lambda: subprocess.run([OBLONG, "-c", DIR + "/config/oblong/config.kdl", "lock"], env=env, capture_output=True, text=True, timeout=TIMEOUT)
    # Several at once (the key, and the idle timer): one lock screen, and nobody says "locked" before it is.
    many = [subprocess.Popen([OBLONG, "-c", DIR + "/config/oblong/config.kdl", "lock"], env=env, stderr=subprocess.PIPE, text=True) for _ in range(4)]
    done = lambda: [p for p in many if p.poll() is not None]
    poll(done)
    check("whoever says so is right", lambda: paint(), 0)
    ends = [(p.wait(TIMEOUT), p.stderr.read()) for p in many]
    check("locked, for all of them", lambda: ends, [(0, "")] * 4)
    check("the window is gone", lambda: paint(), 0)
    check("a dim clock", lambda: seen((0x78, 0x78, 0x78)) > 100)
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
    check("still locked", lambda: (lockers(), paint()), (one, 0))
    os.kill(one[0], 9)
    check("it crashes: another one comes", lambda: len(new := lockers()) == 1 and new != one)
    check("with its clock", lambda: seen((0x78, 0x78, 0x78)) > 100)
    check("and shows nothing else", lambda: paint(), 0)
    tap(30)
    check("it takes the keyboard", lambda: light() > 20)
    # Whoever would start another one dies itself, and so does the next: there always is one again.
    for _ in range(2):
        one, holds = lockers(), lockers("--hold")
        os.kill(holds[0], 9)
        check("another one holds it", lambda: len(new := lockers("--hold")) == 1 and new != holds)
        check("the screen stays", lambda: lockers(), one)
        check("still: locked already", lambda: (again().returncode, lockers()), (0, one))
        os.kill(one[0], 9)
        check("it crashes after that: another one comes", lambda: len(new := lockers()) == 1 and new != one)
        check("with its clock, too", lambda: seen((0x78, 0x78, 0x78)) > 100)
        check("and only that", lambda: paint(), 0)
    holds = lockers("--hold")
    os.kill(holds[0], 9)
    check("and another one", lambda: len(new := lockers("--hold")) == 1 and new != holds)
    started[1].kill()
    check("without uwc they end", lambda: lockers() + lockers("--hold"), [])


def again():
    """oblong crashes and is started again: what went on goes on."""
    def bus():
        spawn(["dbus-daemon", "--session", "--nofork", f"--address=unix:path={DIR}/run/bus"], stdout=subprocess.DEVNULL)
        env.update(DBUS_SESSION_BUS_ADDRESS=f"unix:path={DIR}/run/bus")
        poll(lambda: os.path.exists(DIR + "/run/bus"))
        write("film", "trap 'echo end >> \"$FILE\"; exit' INT; echo begin > \"$FILE\"; while [ -e \"$0\" ]; do sleep 0.1; echo working >&2; done\n")
        os.mkdir(DIR + "/films")
        write("config/oblong/config.kdl", f'record {{ program "sh {DIR}/film"; folder "{DIR}/films"; }}\nnotifications {{ timeout "1s"; }}')
    start(before=bus)
    program = started[-1]
    texts, all_ = lambda: " ".join(bar() or []), lambda: json.loads(oblong("state").stdout)
    films = lambda: [open(f"{DIR}/films/{f}").read().split() for f in os.listdir(DIR + "/films")]
    said = lambda: [f for f in os.listdir(DIR + "/run") if f.startswith("oblong-film")]
    oblong("timer", "1h", "tea"), oblong("timer", "20s", "eggs"), oblong("awake", "2h"), oblong("record")
    poll(lambda: subprocess.run(["notify-send", "-a", "Mail", "Hello", "you"], env=env).returncode == 0)
    check("a notification that was missed", lambda: "1 missed" in texts())
    oblong("quiet", "on")
    everything = lambda: [w for w in ("rec 0:", "eggs", "awake 2h 00m", "quiet, 1 missed") if w not in texts()]
    check("all of it", everything, [])
    check("it films", films, [["begin"]])

    program.kill(), program.wait()
    spawn([OBLONG], env={k: v for k, v in env.items() if k != "DISPLAY"})
    check("another one", lambda: oblong("state").returncode, 0)
    check("everything is still there", everything, [])
    check("both timers", lambda: [l.split()[-1] for l in oblong("timer").stdout.splitlines()], ["eggs", "tea"])
    check("the text of what was missed", lambda: [(n["summary"], n["showing"]) for n in all_()["notifications"]], [("Hello", False)])
    stays("still one film", films, [["begin"]])
    oblong("record")
    check("which can be ended", films, [["begin", "end"]])
    check("and it says so", lambda: "rec 0:" in texts(), False)
    check("nothing is left of it", said, [])
    check("nobody else can read that", lambda: [oct(os.stat(f"{DIR}/run/{f}").st_mode)[-3:] for f in os.listdir(DIR + "/run") if f.endswith(".json")], ["600"])


def monitors():
    """Monitors that are plugged in and out, also while the screen is locked."""
    start(screens="1000x600,800x600")
    names = lambda: sorted(m["name"] for m in uwc("state")["monitors"])
    bars = lambda: sorted((p["monitor"], p["width"]) for p in panels("bar"))
    one, two = ("HEADLESS-1", 1000), ("HEADLESS-2", 800)

    def now(*lines):
        write("uwc.kdl", "options { view-ms 0; }\n" + "\n".join(lines))
    check("a bar on both", bars, [one, two])
    now('monitor "HEADLESS-1" { off }')
    check("one is gone", bars, [two])
    now('monitor "HEADLESS-2" { scale 2.0; }')
    check("it is back, and the other one's is as wide as it is", bars, [one, ("HEADLESS-2", 400)])
    now('monitor "HEADLESS-1" { off }', 'monitor "HEADLESS-2" { off }')
    check("both gone", bars, [])
    now()
    check("both back", bars, [one, two])

    check("locked", lambda: oblong("lock").returncode, 0)
    screen, refused = lockers(), lambda: "locked" in uwc("action focus-next-window").get("error", "")
    for lines, there in [(['monitor "HEADLESS-1" { off }'], ["HEADLESS-2"]), ([], ["HEADLESS-1", "HEADLESS-2"]),
                         (['monitor "HEADLESS-1" { off }', 'monitor "HEADLESS-2" { off }'], []),
                         (['monitor "HEADLESS-1" { scale 1.5; }'], ["HEADLESS-1", "HEADLESS-2"])]:
        now(*lines)
        check(f"monitors: {len(there)}", names, there)
        key(30, True), key(30, False)
        stays("still locked, by the same lock screen", lambda: (refused(), lockers()), (True, screen), 0.3)


def plugging():
    """Monitors that come, go and change at random under panels: every one has its bar in the end."""
    import random
    r = random.Random(2)
    start('idle { dim "never"; lock "never"; screen-off "never"; }', screens="1000x600,800x600,1280x720")
    names = ["HEADLESS-1", "HEADLESS-2", "HEADLESS-3"]
    ob = started[-1]
    until = time.monotonic() + 15
    while time.monotonic() < until and ob.poll() is None:
        k, m = r.random(), r.choice(names)
        if k < 0.3:
            how = lambda: r.choice(["off", "scale 0.5", "scale 1.0", "scale 1.15", "scale 1.5", "scale 3.0", f'mirror "{m}"'])
            rules = [f'monitor "{o}" {{ {how()}; }}' for o in names]
            write("uwc.kdl", "options { view-ms 0; }\n" + "\n".join(rules)), time.sleep(r.choice([0, 0.1, 0.4]))
        elif k < 0.6:
            oblong(r.choice(["launcher", "controls", "canvas", "notifications", "calendar", "clipboard", "power", "bar"]))
        elif k < 0.7:
            key(1, True), key(1, False)
        else:
            uwc(r.choice([f"scale {m} {r.choice([1, 1.25, 2])}", f"position {m} {r.randrange(-3000, 3000)} 0", f"dpms off {m}", "dpms on",
                          f"mode {m} {r.randrange(200, 3000)} {r.randrange(200, 2000)}", f"focus-monitor {m}", "zoom 2", "home"]))
    check("oblong is still there", lambda: (ob.poll(), oblong("state").returncode), (None, 0))
    write("uwc.kdl", "options { view-ms 0; }\n"), [uwc(f"mirror {m} off") for m in names], uwc("dpms on")
    oblong("set", 'bar { show "always"; }')
    bars = lambda: sorted((p["monitor"], round(p["width"])) for p in panels("bar"))
    check("each has its bar, as wide as it is", lambda: len(bars()) == 3 and bars() == sorted((m["name"], round(m["width"])) for m in uwc("state")["monitors"]))
    check("nothing went wrong on the way", lambda: "panicked" in open(DIR + "/log").read(), False)


def greet():
    """The login screen, with a greetd that is not one."""
    start()
    asked, talks = [], []
    server = socket.socket(socket.AF_UNIX)
    server.bind(DIR + "/greetd"), server.listen()
    env.update(GREETD_SOCK=DIR + "/greetd", XDG_DATA_DIRS=DIR + "/share", XDG_STATE_HOME=DIR + "/greeter")
    os.makedirs(DIR + "/share/wayland-sessions"), os.makedirs(DIR + "/greeter")
    for id, name in ("uwc", "uwc"), ("another", "Another one"):
        write(f"share/wayland-sessions/{id}.desktop", f"[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/{id} \"a b\"\nDesktopNames={id};more;\n")
    write("greeter.kdl", 'greeter { users "ann" "bob"; }\nlock { screen-off "never"; }\n')
    def greetd():
        """Somebody connects, for one password: "abc" and then the code "12" are right."""
        while True:
            c, _ = server.accept()
            def say(**m):
                c.sendall(struct.pack("=I", len(json.dumps(m))) + json.dumps(m).encode())
            step = 0
            while head := c.recv(4):
                m = json.loads(c.recv(struct.unpack("=I", head)[0]))
                asked.append(m)
                match m["type"], step:
                    case "create_session", _:
                        step = 1
                        say(type="auth_message", auth_message_type="secret", auth_message="Password: ")
                    case "post_auth_message_response", 1 if m["response"] == "abc":
                        step = 2
                        say(type="auth_message", auth_message_type="info", auth_message="nearly")
                    case "post_auth_message_response", 2:
                        step = 3
                        say(type="auth_message", auth_message_type="visible", auth_message="Code")
                    case "post_auth_message_response", 3 if m["response"] == "12":
                        say(type="success")
                    case "post_auth_message_response", _:
                        say(type="error", error_type="auth_error", description="pam_authenticate: AUTH_ERR")
                    case _:
                        say(type="success")
    threading.Thread(target=greetd, daemon=True).start()
    p = spawn([OBLONG, "-c", DIR + "/greeter.kdl", "greet"])
    check("the login screen", lambda: seen((0x78, 0x78, 0x78)) > 300 and px(5, 5) == BLACK)
    picture("greet")
    def tap(*codes):
        for c in codes:
            key(c, True)
            key(c, False)
    a, b, c, up, tab, enter = 30, 48, 46, 103, 15, 28
    tap(up), tap(tab)
    tap(a), tap(enter)
    check("a wrong password", lambda: [m["type"] for m in asked], ["create_session", "post_auth_message_response", "cancel_session"])
    check("of who was chosen", lambda: (asked[0]["username"], asked[1]["response"]), ("bob", "a"))
    check("it says so", lambda: seen(URGENT) > 20)
    asked.clear()
    tap(a, b, c, enter)
    check("a right one, and something to read", lambda: [m.get("response") for m in asked], [None, "abc", None])
    settled(lambda: shot().tobytes()) # (what is typed before it asks is not for it)
    tap(2, 3)
    picture("greet-code")
    tap(enter)
    check("the session starts", lambda: asked[-1], {"type": "start_session", "cmd": ["'/bin/another' 'a b'"],
          "env": ["XDG_SESSION_TYPE=wayland", "XDG_SESSION_DESKTOP=another", "XDG_CURRENT_DESKTOP=another:more"]})
    check("the login screen ends, and uwc with it", lambda: (p.poll(), started[1].poll()), (0, 0))
    check("it is remembered", lambda: open(DIR + "/greeter/last").read(), "bob\nanother.desktop\n")


def greetfont():
    """The login screen draws with the font that who logged in last wrote down."""
    start()
    me = pwd.getpwuid(os.getuid()).pw_name
    server = socket.socket(socket.AF_UNIX)
    server.bind(DIR + "/greetd"), server.listen()
    env.update(GREETD_SOCK=DIR + "/greetd", XDG_STATE_HOME=DIR + "/greeter")
    os.makedirs(DIR + "/greeter"), os.makedirs(DIR + "/looks", exist_ok=True)
    write(f"looks/{me}", "monospace\n30\n")
    write("greeter.kdl", f'greeter {{ users "{me}"; }}\nlock {{ screen-off "never"; }}\n')
    spawn([OBLONG, "-c", DIR + "/greeter.kdl", "greet"])
    check("the login screen", lambda: seen((0x78, 0x78, 0x78)) > 300 and px(5, 5) == BLACK)
    check("in large letters", lambda: settled(lambda: seen((0x78, 0x78, 0x78))) > 7000)  # (4000 with the size of 13)
    picture("greet-font")


def idle():
    """Nobody is there: dim, lock, screen off."""
    start('idle { dim "2s"; lock "5s"; }; lock { screen-off "2s"; }; record { program "sleep 60"; }')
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
    check("then it is dimmed", lambda: len(panels("dim")), 1)
    oblong("record", "screen"), move(645, 700)
    stays("nor while one is made: it would be in it", lambda: (panels("dim"), lockers()), ([], []), 3)
    oblong("record")
    check("until it is done", lambda: len(panels("dim")), 1)
    move(650, 700)
    oblong("set", 'idle { fullscreen true; awake "uwc.*"; }')
    stays("nor while a program that the config names is to be seen", lambda: panels("dim"), [], 3)
    uwc("panto 3000 0")
    check("beside the screen it does not count, and it is locked", lambda: len(lockers()), 1)
    uwc("panto 0 0")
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
    check("with the pointer", lambda: uwc("state")["keyboard_focus"], {"layer": "oblong-power"})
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
    rest = [("Stay awake", False), ("Do not disturb", False), ("Game mode", False)]
    check("the controls", labels, [("Brightness", None), ("HDR", True), ("Night light", False), *rest])
    kept = lambda: open(DIR + "/state/oblong/hdr-brightness").read() if os.path.exists(DIR + "/state/oblong/hdr-brightness") else ""
    check("written down", kept, f"{monitor()['name']} 203 40\n")
    oblong("hdr", "off")
    check("HDR off", lambda: monitor()["hdr"] is None)

    blue = lambda: (monitor()["white_point"] or [1, 1, 1])[2]
    check("day", blue, 1)
    oblong("night")
    check("night: less blue", lambda: 0.3 < blue() < 0.7)
    check("the switch", labels, [("HDR", False), ("Night light", True), *rest])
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
    # The next day: uwc starts with what its config says, and oblong remembers.
    [p.kill() for p in started[-2:]], [p.wait() for p in started[-2:]]
    for f in os.listdir(DIR + "/run"):
        os.remove(f"{DIR}/run/{f}")
    spawn([UWC, "--headless", "1000x600", "-c", DIR + "/uwc.kdl"])
    connect()
    spawn([OBLONG])
    check("it runs again", lambda: oblong("state").returncode, 0)
    oblong("hdr")
    check("as bright as it was", lambda: (monitor()["hdr"] or {}).get("white"), 40)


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
    r = subprocess.run([OBLONG, "doctor"], env=env, capture_output=True, text=True, timeout=TIMEOUT)
    check("the doctor", lambda: [l.split()[:2] for l in r.stdout.splitlines() if " uwc " in l or " config " in l],
          [["ok", "config"], ["ok", "uwc"]])
    # That of the system is under it: a link to another file is noticed too.
    write("one.kdl", "bar { height 34; shift 0; }"), write("two.kdl", "bar { height 36; }")
    os.symlink(DIR + "/one.kdl", DIR + "/system/oblong/config.kdl")
    check("the config of the system", lambda: panels("bar")[0]["height"], 34)
    write("config/oblong/config.kdl", "bar { height 32; }")
    check("yours goes over it", lambda: panels("bar")[0]["height"], 32)
    write("config/oblong/config.kdl", "bar { shift 1; }")
    check("for what it says", lambda: panels("bar")[0]["height"], 34)
    os.symlink(DIR + "/two.kdl", DIR + "/new.kdl"), os.rename(DIR + "/new.kdl", DIR + "/system/oblong/config.kdl")
    check("another one", lambda: panels("bar")[0]["height"], 36)
    write("two.kdl", "bar { height; }")
    check("a mistake there", lambda: (json.loads(oblong("state").stdout)["config_error"] or "").startswith(DIR + "/system/oblong/config.kdl, line 1"))
    write("two.kdl", "")
    check("put right too", lambda: (json.loads(oblong("state").stdout)["config_error"], panels("bar")[0]["height"]), (None, 28))
    # A link on the way to it that goes elsewhere, and a directory above it that is replaced.
    for n in (41, 42, 43):
        os.makedirs(f"{DIR}/store/{n}/oblong"), write(f"store/{n}/oblong/config.kdl", f"bar {{ height {n}; }}")
    write("config/oblong/config.kdl", ""), os.remove(DIR + "/system/oblong/config.kdl")
    os.symlink(DIR + "/store/41", DIR + "/static"), os.symlink(DIR + "/static/oblong/config.kdl", DIR + "/system/oblong/config.kdl")
    check("by way of two links", lambda: panels("bar")[0]["height"], 41)
    os.symlink(DIR + "/store/42", DIR + "/new"), os.rename(DIR + "/new", DIR + "/static")
    check("the one in the middle changes", lambda: panels("bar")[0]["height"], 42)
    os.rename(DIR + "/config", DIR + "/before"), os.rename(DIR + "/store/43", DIR + "/config")
    check("all of ~/.config is another one", lambda: panels("bar")[0]["height"], 43)
    oblong("set", "bar { height 50; }")
    write("config/oblong/other", "")
    stays("another file next to it changes nothing", lambda: panels("bar")[0]["height"], 50)
    second = subprocess.run([OBLONG], env=env, capture_output=True, text=True, timeout=TIMEOUT)
    check("only one runs", lambda: (second.returncode, "runs already" in second.stderr), (1, True))


def language():
    """What it says in another language: that of the system, and another one while it runs."""
    os.environ["LC_ALL"] = "nl_NL.UTF-8"
    start(before=lambda: env.update(LC_ALL="nl_NL.UTF-8"))
    del os.environ["LC_ALL"]
    days = lambda all: any(f"{d} {time.gmtime().tm_mday} " in " ".join(bar()) for d in all.split())
    oblong("bar", "show")
    check("without a config too", lambda: any(d in " ".join(bar()).split() for d in "ma di wo do vr za zo".split()))
    write("config/oblong/config.kdl", 'bar { clock { format "%A %-d %B"; } }\n')
    check("the day", lambda: days("maandag dinsdag woensdag donderdag vrijdag zaterdag zondag"))
    oblong("keys")
    check("a list", lambda: (json.loads(oblong("state").stdout)["list"] or {}).get("title"), "Toetsen")
    picture("dutch")
    write("config/oblong/config.kdl", 'language "de"\nbar { clock { format "%A %-d %B"; } }\n')
    check("the config goes over it", lambda: days("Montag Dienstag Mittwoch Donnerstag Freitag Samstag Sonntag"))
    write("config/oblong/config.kdl", 'language "en"\nbar { clock { format "%A %-d %B"; } }\n')
    check("English", lambda: days("Monday Tuesday Wednesday Thursday Friday Saturday Sunday"))
    write("config/oblong/config.kdl", 'language "xx"')
    check("one that there is not", lambda: "one of system, en" in (json.loads(oblong("state").stdout)["config_error"] or ""))


def wallpaper():
    """The small map in the bar, the wallpapers of a folder, and the font that is written down for the login screen."""
    start('wallpaper { folder "~/pics"; }\nfont "monospace" size=15', before=lambda: os.mkdir(DIR + "/looks"))
    me = pwd.getpwuid(os.getuid()).pw_name
    check("the font is written down", lambda: open(f"{DIR}/looks/{me}").read().split("\n")[1], "15")
    write("config/oblong/config.kdl", 'wallpaper { folder "~/pics"; }\nfont "monospace" size=16')
    check("and again", lambda: open(f"{DIR}/looks/{me}").read().split("\n")[1], "16")

    small = lambda: next((c for b in panels("bar")[:1] for c in b["contents"] if c.get("map")), None)
    check("no window: no map in the bar", small, None)
    window("Far", 3000, 100, 300, 200)
    uwc("panto 0 0")
    check("a window: the small map", lambda: small() is not None)
    picture("small-map")
    c = small()
    click(c["x"] + c["width"] / 2, 14)
    check("a click on it opens the large one", lambda: len(panels("canvas")), 1)
    oblong("canvas")

    os.mkdir(DIR + "/pics")
    for name, color in ("blue", (0, 0, 200)), ("green", (0, 200, 0)):
        Image.new("RGB", (64, 64), color).save(f"{DIR}/pics/{name}.png")
    rows = lambda: [(r["text"], r["on"]) for r in (json.loads(oblong("state").stdout)["list"] or {}).get("rows", []) if r and "text" in r]
    check("it answers", lambda: oblong("wallpaper").returncode, 0)
    check("the pictures, and none", rows, [("Only for tag 1", False), ("Random, every 10m", False), ("No wallpaper", True), ("blue", False), ("green", False)])
    check("small ones of them in the list", lambda: seen((0, 0, 200)) > 1000 and seen((0, 200, 0)) > 1000)
    picture("wallpapers")
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    press = lambda c: (key(c, True), key(c, False))
    press(108), press(28)  # down, enter
    check("chosen: it is behind everything", lambda: px(1000, 600), (0, 0, 200))
    check("and in uwc's config", lambda: f'background-image "{DIR}/pics/blue.png"' in open(DIR + "/uwc.kdl").read())
    check("the list shows which", rows, [("Only for tag 1", False), ("Random, every 10m", False), ("No wallpaper", False), ("blue", True), ("green", False)])
    check("what else was there stays", lambda: 'root-color "#406040"' in open(DIR + "/uwc.kdl").read())
    press(1)
    oblong("wallpaper", "next")
    check("the next one", lambda: px(1000, 600), (0, 200, 0))
    oblong("wallpaper", "next")
    check("round", lambda: px(1000, 600), (0, 0, 200))
    oblong("wallpaper", "previous")
    check("and back", lambda: px(1000, 600), (0, 200, 0))
    oblong("wallpaper")
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    press(102), press(108), press(108), press(28)  # home, down, down, enter
    check("none", lambda: px(1000, 600), (0x40, 0x60, 0x40))
    check("written down too", lambda: 'background-image ""' in open(DIR + "/uwc.kdl").read())
    press(1)

    uwc("view 2")
    oblong("wallpaper")
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    press(102), press(28)  # home, enter: only for this tag
    check("for this tag only", lambda: rows()[0], ("Only for tag 2", True))
    press(108), press(108), press(108), press(28)  # past "random" and "no wallpaper" to blue
    check("behind this tag", lambda: px(1000, 600), (0, 0, 200))
    check("in a block of its own", lambda: f'tag 2 {{\n    background-image "{DIR}/pics/blue.png"' in open(DIR + "/uwc.kdl").read())
    check("it can be given up", lambda: [r[0] for r in rows()][:2], ["Only for tag 2", "The same as the other tags"])
    press(1)
    uwc("view 1")
    check("not behind the others", lambda: px(1000, 600), (0x40, 0x60, 0x40))
    uwc("view 2")
    check("and behind it again", lambda: px(1000, 600), (0, 0, 200))
    oblong("wallpaper", "next")
    check("the next one is for this tag", lambda: px(1000, 600), (0, 200, 0))
    uwc("view 1")
    check("still not for the others", lambda: px(1000, 600), (0x40, 0x60, 0x40))
    uwc("view 2")
    oblong("wallpaper")
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    press(102), press(108), press(28)  # "the same as the other tags"
    check("given up", lambda: (px(1000, 600), "tag 2" in open(DIR + "/uwc.kdl").read()), ((0x40, 0x60, 0x40), False))

    pictures, config = [(0, 0, 200), (0, 200, 0)], lambda: open(DIR + "/config/oblong/config.kdl").read()
    was = open(DIR + "/uwc.kdl").read()
    press(102), press(108), press(28)  # home, down, enter: by chance
    check("by chance: one at once", lambda: px(1000, 600) in pictures)
    check("written down in oblong's config", lambda: 'every "10m"' in config())
    check("uwc's is left alone", lambda: open(DIR + "/uwc.kdl").read(), was)
    press(1)
    first = settled(lambda: px(1000, 600))
    oblong("wallpaper", "random")
    check("another one when asked", lambda: px(1000, 600), pictures[1 - pictures.index(first)])
    write("config/oblong/config.kdl", 'wallpaper { folder "~/pics"; every "1s"; }')
    check("and by itself", lambda: px(1000, 600), pictures[0])
    check("and the next", lambda: px(1000, 600), pictures[1])
    oblong("wallpaper")
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    press(102), press(108), press(108), press(28)  # "no wallpaper"
    check("none ends that", lambda: (px(1000, 600), 'every "never"' in config()), ((0x40, 0x60, 0x40), True))
    stays("and stays", lambda: px(1000, 600), (0x40, 0x60, 0x40), 2)
    press(1)
    os.mkdir(DIR + "/pics/Red")
    Image.new("RGB", (64, 64), (200, 0, 0)).save(f"{DIR}/pics/Red/red.png")
    oblong("wallpaper")
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    check("a folder in it is a set", lambda: rows()[3:], [("All pictures", True), ("Red", False), ("blue", False), ("green", False), ("red", False)])
    picture("wallpaper-sets")
    press(102), [press(108) for _ in range(4)], press(28)
    check("only that one", lambda: rows()[3:], [("All pictures", False), ("Red", True), ("red", False)])
    check("in oblong's config", lambda: 'set "Red"' in config())
    press(1)
    oblong("wallpaper", "random")
    check("and by chance too", lambda: px(1000, 600), (200, 0, 0))

    # A set for one tag, by hand and in the list.
    os.mkdir(DIR + "/pics/White")
    Image.new("RGB", (64, 64), (250, 250, 250)).save(f"{DIR}/pics/White/white one.png")
    uwc("view 3")
    was = open(DIR + "/uwc.kdl").read()
    write("config/oblong/config.kdl", 'wallpaper { folder "~/pics"; tag 3 { set "White"; }; }')
    check("a tag with a set of its own", lambda: px(1000, 600), (250, 250, 250))
    uwc("view 4")
    check("the others have what they had", lambda: px(1000, 600), (200, 0, 0))
    oblong("wallpaper")
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    check("not only for this one", lambda: rows()[0], ("Only for tag 4", False))
    press(102), press(28)  # only for this one
    check("now it is", lambda: rows()[0], ("Only for tag 4", True))
    chosen = lambda: (lambda l: l["rows"][l["at"]]["text"])(json.loads(oblong("state").stdout)["list"])
    for _ in range(20):
        if chosen() == "Red":
            break
        press(108)
    press(28)
    check("a set for it", lambda: "tag 4 {" in config() and config().count("set") == 2)
    check("behind it", lambda: px(1000, 600), (200, 0, 0))
    check("the list says so", lambda: rows()[:2] + [r for r in rows() if r[0] in ("Red", "All pictures")],
          [("Only for tag 4", True), ("The same as the other tags", False), ("All pictures", False), ("Red", True)])
    press(1)
    uwc("view 3")
    check("the other one still has its own", lambda: px(1000, 600), (250, 250, 250))
    uwc("reload")
    stays("also when uwc has read its config", lambda: px(1000, 600), (250, 250, 250))
    check("which is left alone", lambda: open(DIR + "/uwc.kdl").read(), was)
    oblong("wallpaper")
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    press(102), press(108), press(28)  # the same as the other tags
    check("given up", lambda: "tag 3" not in config() and px(1000, 600) != (250, 250, 250))
    press(1)


def game():
    """Game mode: by itself while a game fills the screen, by hand, and all as it was afterwards."""
    said = lambda: open(DIR + "/said").read().split("\n")
    start('game { auto "uwc.pai*"; }', before=fakes)
    now = lambda: (s := json.loads(oblong("state").stdout), (s["game"], s["quiet"], len(panels("bar"))))[1]
    texts = lambda: " ".join(bar() or [])
    check("no game", now, (False, False, 1))
    i = window("Game", 100, 100, 300, 200)
    stays("nor by its window alone", now, (False, False, 1))
    uwc(f"focus {i}"), uwc("action toggle-fullscreen")
    check("it fills the screen: quiet, and no bar", now, (True, True, 0))
    check("fast", lambda: "oblong holds performance" in said())
    uwc("view 2")
    check("another tag: as it was", now, (False, False, 1))
    check("not fast any more", lambda: "released 7" in said())
    uwc("view 1")
    check("and back", now, (True, True, 0))
    oblong("bar")
    check("the bar when asked for, which says so", lambda: (now(), "game" in texts()), ((True, True, 1), True))
    oblong("quiet")
    check("and notifications", now, (True, False, 1))
    oblong("game")
    check("off by hand", now, (False, False, 1))
    uwc("action toggle-fullscreen")
    poll(lambda: not any(w["fullscreen"] for w in uwc("state")["windows"]))
    time.sleep(0.3)   # (oblong hears of it too: what was said by hand is over then)
    uwc("action toggle-fullscreen")
    check("the next one is a game again", now, (True, True, 0))
    uwc("action toggle-fullscreen")
    check("over", now, (False, False, 1))
    oblong("quiet", "on"), oblong("game", "on")
    check("by hand", now, (True, True, 0))
    oblong("game", "off")
    check("your own do not disturb is still there", now, (False, True, 1))
    oblong("quiet", "off"), oblong("controls")
    poll(lambda: "oblong-controls" in str(uwc("state")["keyboard_focus"]))
    switch = lambda: next(((r["label"], r["on"]) for r in panels("controls")[0]["rows"] if r["label"] == "Game mode"), None)
    check("in the controls", switch, ("Game mode", False))
    n = [r["label"] for r in panels("controls")[0]["rows"]].index("Game mode")
    [(key(108, True), key(108, False)) for _ in range(n)], key(28, True), key(28, False)
    check("which turn it on", lambda: (switch(), now()[0]), (("Game mode", True), True))


def extras():
    """About the computer in the bar, and windows and places in the launcher."""
    start()
    check("the processor and the memory", lambda: [bool(re.fullmatch(p, next((t for t in bar() if t.startswith(p[:3])), ""))) for p in (r"cpu \d+%", r"mem \d+\.\dG")], [True, True])
    window("Far away", 3000, 100, 300, 200)
    uwc("view 2"), window("Elsewhere", 0, 0, 300, 200), uwc("view 1")
    uwc("panto 0 0"), uwc("zone save the desk")
    uwc("panto 5000 0")
    press = lambda c: (key(c, True), key(c, False))
    focus = "xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync"
    def search(text):
        subprocess.run(focus, shell=True, env=env)
        oblong("launcher")
        poll(lambda: uwc("state")["keyboard_focus"] == {"layer": "oblong-launcher"})
        subprocess.run(["xdotool", "type", text], env=env, check=True)
    chosen = lambda: panels("launcher")[0]["chosen"]
    focused = lambda: next((w["title"] for w in uwc("state")["windows"] if w["focused"]), None)
    search("elsewh")
    check("a window by its title", chosen, "Elsewhere")
    picture("launcher-window")
    press(28)
    check("on another tag", focused, "Elsewhere")
    uwc("view 1"), uwc("panto 5000 0")
    search("desk")
    check("a zone by its name", chosen, "the desk")
    press(28)
    check("the view goes there", lambda: abs(uwc("state")["monitors"][0]["viewport"]["x"]) < 100)


def keys():
    """The list of the keys: by itself the first time, with what uwc has now, and what is typed finds."""
    start(before=lambda: os.remove(DIR + "/state/oblong/keys-shown"))
    state = lambda: json.loads(oblong("state").stdout)["list"]
    rows = lambda: [r for r in (state() or {"rows": []})["rows"]]
    press = lambda c, *with_: ([key(w, True) for w in with_], key(c, True), key(c, False), [key(w, False) for w in with_])
    about = lambda: [r["about"] for r in rows() if "about" in r]
    check("it shows by itself", lambda: state() and state()["title"], "Keys")
    check("by what they are about", about, ["Programs", "Canvas", "Windows", "Tiling", "Tags", "System", "In the mode resize"])
    check("wider than other lists", lambda: panels("list")[0]["width"], 540)
    picture("keys")
    check("the keyboard", lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    press(ESC)
    check("away", lambda: (state(), os.path.exists(DIR + "/state/oblong/keys-shown")), (None, True))
    oblong("keys")
    check("the command", lambda: len(rows()) > 60)
    poll(lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    [press(c) for c in (24, 47, 18, 19, 47)]  # o v e r v
    check("what is typed finds", lambda: [(r.get("about") or r["text"], r.get("right")) for r in rows()],
          [("Canvas", None), ("Toggle overview", "Super+O")])
    write("uwc.kdl", 'options { view-ms 0; }\nbinds defaults=true { Mod+O title="Overview of all" { toggle-overview; }\nMod+D title="Overview by oblong" { spawn "oblong" "canvas"; } }\n')
    check("another config of uwc", lambda: [r.get("about") or r["text"] for r in rows()], ["oblong", "Overview by oblong", "Canvas", "Overview of all"])
    press(28)
    check("Enter closes it", state, None)
    oblong("keys"), oblong("keys")
    check("the same command, too", state, None)


def replaced():
    """It starts with a mistake in your config, and its program is replaced while it runs, as an update does."""
    global OBLONG
    mine = OBLONG
    def before():
        global OBLONG
        write("system/oblong/config.kdl", "bar { height 34; }")
        OBLONG = shutil.copy(mine, DIR + "/oblong")
    start("bar { height; }", before=before)
    check("the mistake is told", lambda: json.loads(oblong("state").stdout)["config_error"] is not None)
    check("and there is what the system says", lambda: panels("bar")[0]["height"], 34)
    write("config/oblong/config.kdl", 'idle { lock "1s"; }')
    os.remove(OBLONG)
    OBLONG = mine
    check("it still locks the screen", lambda: len(lockers()), 1)
    check("really", lambda: "locked" in uwc("action focus-next-window").get("error", ""))
    os.kill(lockers()[0], 9)
    check("also after a crash", lambda: len(lockers()), 1)


def settings():
    """The window with all settings: it changes both config files, and only what it should."""
    start("// Mine.\nbar {\n    height 30 // px\n}\n")
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    move(640, 5)
    of = lambda: next((w for w in uwc("state")["windows"] if w["app_id"] == "oblong-settings"), None)
    def open_(*words):
        spawn([OBLONG, "settings", *words])
        check("the window has the keyboard", lambda: (w := of()) and w["focused"] and uwc("state")["keyboard_focus"] == {"window": w["id"]})
    def typed(text):
        subprocess.run(["xdotool", "type", text], env=env, check=True)
    def press(*names):
        subprocess.run(["xdotool", "key", *names], env=env, check=True)
    def file(name):
        return open(f"{DIR}/{name}").read()
    own, theirs = (lambda: file("config/oblong/config.kdl")), (lambda: file("uwc.kdl"))
    at_first = theirs()
    option = lambda name: uwc(f"get {name}").get("value")
    comes = option("corner-radius")
    open_()
    picture("settings")
    # uwc's.
    typed("corner radius")
    press("Right")
    check("an arrow key: one more", lambda: option("corner-radius"), comes + 1)
    check("in uwc's file, next to what was there", theirs, at_first.replace("; }", f"; corner-radius {comes + 1:g}; }}"))
    press("Return", "ctrl+u")
    typed("999")
    press("Return")
    picture("settings-wrong")
    stays("too much is not taken", lambda: option("corner-radius"), comes + 1)
    press("ctrl+u")
    typed("4,5")
    press("Return")
    check("typed", lambda: option("corner-radius"), 4.5)
    press("Delete")
    check("as it comes: without the line", theirs, at_first)
    check("and uwc knows", lambda: option("corner-radius"), comes)
    press("ctrl+z")
    check("undone", lambda: option("corner-radius"), 4.5)
    press("Escape")
    typed("background grid")
    press("Return")
    picture("settings-choices")
    press("Down", "Return")
    check("one of a few words", lambda: option("background-grid"), "dots")
    press("Escape")
    # oblong's.
    typed("bar height")
    press("Right", "Right")
    check("two more, and the comments stay", own, "// Mine.\nbar {\n    height 32 // px\n}\n")
    check("the bar is higher", lambda: panels("bar")[0]["height"], 32)
    press("Escape")
    typed("bar left")
    press("Return", "ctrl+u")
    typed("title, nonsense")
    press("Return")
    picture("settings-error")
    stays("what oblong would not take is not written", lambda: "nonsense" in own(), False)
    press("ctrl+u")
    typed("title tags")
    press("Return")
    check("it was still there to be made right", lambda: 'left "title" "tags"' in own())
    press("Escape")
    typed("colors text")
    press("Return", "ctrl+u")
    typed("ff8800")
    press("Return")
    check("a color", lambda: 'colors {\n    text "#ff8800"\n}' in own())
    press("Escape")
    # A monitor: it goes back when nobody says that the picture is right.
    name = uwc("state")["monitors"][0]["name"]
    was = theirs()
    typed("monitors scale")
    press("Return", "ctrl+u")
    typed("1.5")
    press("Return")
    check("another scale", lambda: uwc("state")["monitors"][0]["scale"], 1.5)
    picture("settings-keep")
    press("Escape")
    check("not right: it goes back", lambda: (uwc("state")["monitors"][0]["scale"], theirs()), (1, was))
    # Only one of it, and what somebody else writes shows in it.
    i = of()["id"]
    check("once more: the same window", lambda: oblong("settings").returncode, 0)
    check("there is one", lambda: [w["id"] for w in uwc("state")["windows"]], [i])
    # It is closed (there may be nothing to see) before anybody said so: back too, and only that.
    press("ctrl+u")
    typed("monitors scale")
    press("Return", "ctrl+u")
    typed("1.5")
    press("Return")
    check("another scale again", lambda: uwc("state")["monitors"][0]["scale"], 1.5)
    press("ctrl+u")
    typed("corner radius")
    press("Right")
    check("something else meanwhile", lambda: "corner-radius" in theirs())
    uwc(f"close {i}")
    check("away with it", of, None)
    check("the scale goes back", lambda: uwc("state")["monitors"][0]["scale"], 1)
    check("nothing else does", lambda: "corner-radius" in theirs() and "scale" not in theirs())
    # What cannot be read is not written over.
    broken = b'bar { height 30; } // \xff\n'
    open(DIR + "/config/oblong/config.kdl", "wb").write(broken)
    open_()
    typed("bar height")
    press("Right")
    picture("settings-unreadable")
    stays("a file that is no text stays as it is", lambda: open(DIR + "/config/oblong/config.kdl", "rb").read(), broken)
    press("Escape", "Escape")
    check("closed", of, None)


def tasks():
    """What runs, and ending it."""
    def files():
        write("stubborn.py", "import signal, time\nsignal.signal(signal.SIGTERM, lambda *a: None)\nx = bytearray(200 << 20)\nprint('on', flush=True)\nwhile True: time.sleep(60)\n")
        shutil.copy(shutil.which("sleep"), DIR + "/busybee")
    start("", before=files)
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    press = lambda *names: subprocess.run(["xdotool", "key", *names], env=env, check=True)
    typed = lambda text: subprocess.run(["xdotool", "type", text], env=env, check=True)
    state = lambda: json.loads(oblong("state").stdout)["list"] or {"rows": [], "title": None}
    rows = lambda: {r["text"]: r["right"].replace("\u2007", " ").split() for r in state()["rows"]}
    first, second = spawn([DIR + "/busybee", "600"]), spawn([DIR + "/busybee", "601"])
    hog = spawn([sys.executable, DIR + "/stubborn.py"], stdout=subprocess.PIPE)
    hog.stdout.readline()
    check("there is something to click", lambda: any(t.startswith("cpu") for t in bar()))
    click(cell("cpu"), 10)
    check("a click on the processor in the bar: what runs", lambda: (state()["title"], any(r.split(" (")[0] == "uwc" for r in rows())), ("Programs, by processor", True))
    check("two of one program are one", lambda: "busybee (2)" in rows())
    check("with how much memory it has", lambda: 195 <= int(rows()["stubborn.py"][1].rstrip("M")) <= 260)
    check("it has the keyboard", lambda: "oblong-list" in str(uwc("state")["keyboard_focus"]))
    press("Right")
    size_ = lambda t: float(t[:-1]) * (1024 if t[-1] == "G" else 1)
    check("by memory", lambda: (s := [size_(r["right"].replace("\u2007", " ").split()[1]) for r in state()["rows"]]) == sorted(s, reverse=True) and len(s) > 3)
    picture("tasks")
    typed("busyb")
    check("typed: only that", lambda: list(rows()), ["busybee (2)"])
    press("Delete")
    check("it is asked first", lambda: "Once more" in state()["note"])
    picture("tasks-sure")
    stays("and nothing has happened", lambda: (first.poll(), second.poll()), (None, None))
    press("BackSpace"), press("Delete")
    check("another key in between: asked again", lambda: "Once more" in state()["note"])
    stays("still there", lambda: (first.poll(), second.poll()), (None, None), 0.3)
    press("Delete")
    check("ended, both of them", lambda: (first.poll(), second.poll()), (-15, -15))
    check("and gone from the list", lambda: list(rows()), [])
    press("ctrl+u"), typed("stubborn")
    check("the other one", lambda: list(rows()), ["stubborn.py"])
    press("Delete"), press("Delete")
    check("asked to stop", lambda: "Shift+Delete" in state()["note"])
    stays("but it does not", hog.poll, None)
    press("shift+Delete")
    stays("not without asking either", hog.poll, None, 0.3)
    press("shift+Delete")
    check("then it is not asked", hog.poll, -9)
    press("ctrl+u"), typed("uwc"), press("Home")
    # (There are more of it while other sections run.)
    check("uwc itself", lambda: any(r.split(" (")[0] == "uwc" for r in rows()))
    press("Delete")
    check("that is another question", lambda: "session may need uwc" in state()["note"])
    press("Escape")
    check("away", panels, [p for p in panels() if p["panel"] == "bar"])
    one = window("One", 100, 120, 300, 200)
    window("Two", 600, 120, 300, 200)
    oblong("tasks", "memory")
    check("from the command, by memory", lambda: state()["title"], "Programs, by memory")
    oblong("tasks")
    check("again in the other order", lambda: state()["title"], "Programs, by processor")
    oblong("tasks")
    check("and away", lambda: state()["title"], None)


def fixed():
    """Configs that are not ours to change (Home Manager's): what is changed goes into files of our own, over them."""
    def links():
        # (As it is there: a link to a file in a directory that nobody writes in.)
        os.makedirs(DIR + "/store")
        for link, text in (("config/oblong/config.kdl", "bar { height 30; }\nwallpaper { every \"never\"; }\n"), ("uwc.kdl", open(DIR + "/uwc.kdl").read())):
            to = "store/" + link.replace("/", "-")
            write(to, text)
            os.path.lexists(f"{DIR}/{link}") and os.remove(f"{DIR}/{link}")
            os.symlink(f"{DIR}/{to}", f"{DIR}/{link}")
        os.chmod(DIR + "/store", 0o500)
        atexit.register(lambda d=DIR: os.path.exists(d + "/store") and os.chmod(d + "/store", 0o700))
    start(None, links)
    if os.access(DIR + "/store", os.W_OK):
        return print("  (root can write everywhere: the read-only config is not tried)")
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    move(640, 5)
    read = lambda name: open(f"{DIR}/{name}").read() if os.path.exists(f"{DIR}/{name}") else None
    config, theirs = read("config/oblong/config.kdl"), read("uwc.kdl")
    ours, for_uwc = (lambda: read("state/oblong/changes.kdl")), (lambda: read("state/oblong/uwc.kdl"))
    of = lambda: next((w for w in uwc("state")["windows"] if w["app_id"] == "oblong-settings"), None)
    height = lambda: panels("bar")[0]["height"]
    def typed(text):
        subprocess.run(["xdotool", "type", text], env=env, check=True)
    def press(*names):
        subprocess.run(["xdotool", "key", *names], env=env, check=True)
    def open_():
        spawn([OBLONG, "settings"])
        check("the window has the keyboard", lambda: (w := of()) and w["focused"] and uwc("state")["keyboard_focus"] == {"window": w["id"]})
    check("the bar is as the config says", height, 30)
    open_()
    typed("bar height")
    press("Right")
    check("a change is in our own file", ours, "bar {\n    height 31\n}\n")
    check("and counts", height, 31)
    press("Delete")
    check("without it the config counts again", height, 30)
    press("Delete")
    check("as it comes, though the config says something else", height, 28)
    press("ctrl+z")
    check("undone", height, 30)
    press("Right")
    check("once more", height, 31)
    # uwc's config does not include ours yet: the window says which line it needs.
    press("ctrl+u")
    typed("corner radius")
    comes = uwc("get corner-radius")["value"]
    press("Right")
    check("a change of uwc is only for now", lambda: uwc("get corner-radius")["value"], comes + 1)
    picture("fixed-uwc")
    stays("and in no file", for_uwc, None)
    press("Escape", "Escape")
    check("closed", of, None)
    # Somebody adds that line.
    os.chmod(DIR + "/store", 0o700)
    theirs += 'include "~/state/oblong/uwc.kdl" optional=true\n'
    write("uwc.kdl", theirs)
    os.chmod(DIR + "/store", 0o500)
    check("uwc has read it", lambda: uwc("get corner-radius")["value"], comes)
    open_()
    typed("corner radius")
    press("Right")
    check("now it stays", for_uwc, f"options {{\n    corner-radius {comes + 1:g}\n}}\n")
    check("and counts for uwc", lambda: uwc("get corner-radius")["value"], comes + 1)
    press("ctrl+u")
    typed("tile cycle")
    press("Return")
    check("every key goes to the window", lambda: uwc("state")["shortcuts_inhibited"])
    press("super+shift+F7")
    keys = lambda what: [b["keys"] for b in uwc("binds")["binds"] if b["what"] == what]
    check("a key too", lambda: keys("tile cycle"), ["Super+Shift+F7"])
    press("Escape", "Escape")
    check("closed again", of, None)
    check("nobody touched the configs", lambda: (read("config/oblong/config.kdl"), read("uwc.kdl")), (config, theirs))
    check("doctor says where it is", lambda: "changes.kdl, over yours" in oblong("doctor").stdout)
    # Started again it is still so, and a mistake in there does not take the rest away for good.
    write("state/oblong/changes.kdl", "bar { height 33; }\n")
    check("a change by hand counts at once", height, 33)


def binds():
    """Another key for something, in the settings window."""
    start()
    move(640, 5)
    def press(*names):
        subprocess.run(["xdotool", "key", *names], env=env, check=True)
    def typed(text):
        subprocess.run(["xdotool", "type", text], env=env, check=True)
    theirs = lambda: open(DIR + "/uwc.kdl").read()
    at_first = theirs()
    keys = lambda what: [b["keys"] for b in uwc("binds")["binds"] if b["what"] == what]
    of = lambda: next((w for w in uwc("state")["windows"] if w["app_id"] == "oblong-settings"), None)
    check("the display has the keyboard", lambda: subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env).returncode, 0)
    spawn([OBLONG, "settings", "keys"])
    check("the window has the keyboard", lambda: (w := of()) and uwc("state")["keyboard_focus"] == {"window": w["id"]})
    move(640, 400)
    zoomed = lambda: uwc("state")["monitors"][0]["viewport"]["zoom"]
    # A key that uwc has a bind for itself: it comes to the window all the same.
    typed("tile cycle")
    press("Return")
    held = lambda: uwc("state")["shortcuts_inhibited"]
    check("every key goes to the window", held)
    picture("binds-press")
    press("a")
    stays("a letter alone is for typing", lambda: (held(), theirs()), (True, at_first))
    press("super+minus")
    check("it is asked: that is of something else", held, False)
    picture("binds-sure")
    stays("nothing has happened yet", lambda: (zoomed(), theirs()), (1, at_first))
    press("Escape")
    press("Return")
    check("once more", held)
    press("super+shift+F7")
    line = lambda *l: at_first + "\nbinds defaults=true {\n" + "".join(f"    {x}\n" for x in l) + "}\n"
    check("in uwc's config", theirs, line("Mod+Shift+F7 { tile-cycle; }", "Mod+G { none; }"))
    check("uwc knows", lambda: keys("tile cycle"), ["Super+Shift+F7"])
    check("which has the keys again", held, False)
    picture("binds-other")
    tiling = lambda: any(t["tiling"] for t in uwc("state")["monitors"][0]["tags"])
    press("super+g")
    stays("the old key does nothing", tiling, False)
    press("super+shift+F7")
    check("the new one does it", tiling)
    press("Return", "Escape")
    check("back out of it", held, False)
    press("Delete")
    check("as it comes", theirs, at_first)
    check("and uwc knows that", lambda: keys("tile cycle"), ["Super+G"])
    # (It writes before it lets go: this would be the hold of the key before.)
    check("and has the keys", held, False)
    # The key of something else.
    press("Return")
    check("again", held)
    press("super+minus")
    check("asked", held, False)
    press("Return")
    check("that has none now", lambda: (keys("tile cycle"), keys("zoom 0.8")), (["Super+minus"], []))
    press("ctrl+z")
    check("undone", theirs, at_first)
    # A command of your own.
    press("Escape")
    typed("run a command")
    press("Return")
    typed("echo it > $HOME/ran")
    press("Return")
    check("now its key", held)
    press("ctrl+alt+r")
    check("it is there", lambda: keys("echo it > $HOME/ran"), ["Ctrl+Alt+R"])
    check("and the keys are uwc's again", held, False)
    press("ctrl+alt+r")
    check("it runs", lambda: os.path.exists(DIR + "/ran"))
    press("Escape")
    typed("echo it")
    press("Return")
    check("its key", held)
    press("Delete")
    check("without a key it is gone", theirs, at_first)


def mousebinds():
    """Another button of the mouse, the wheel, and a key of a mode, in the settings window."""
    start()
    move(640, 5)
    press = lambda *names: subprocess.run(["xdotool", "key", *names], env=env, check=True)
    typed = lambda text: subprocess.run(["xdotool", "type", text], env=env, check=True)
    theirs = lambda: open(DIR + "/uwc.kdl").read()
    at_first = theirs()
    of = lambda action, mode=None: [b["keys"] for b in uwc("binds")["binds"] if b["action"] == action and b["mode"] == mode]
    me = lambda: next((w for w in uwc("state")["windows"] if w["app_id"] == "oblong-settings"), None)
    check("the display has the keyboard", lambda: subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env).returncode, 0)
    spawn([OBLONG, "settings", "keys"])
    check("the window has the keyboard", lambda: (w := me()) and uwc("state")["keyboard_focus"] == {"window": w["id"]})
    move(640, 400)
    where = lambda: [me()[k] for k in ("x", "y", "width", "height")]
    zoomed = lambda: uwc("state")["monitors"][0]["viewport"]["zoom"]
    held = lambda: uwc("state")["shortcuts_inhibited"]
    def used(mod, button, moves=0):
        subprocess.run(["xdotool", "keydown", mod, "mousedown", str(button), "mousemove_relative", "--", str(moves), "0", "mouseup", str(button), "keyup", mod], env=env, check=True)
    def start_of(what):
        press("ctrl+u")
        typed(what)
        press("Return")
        check(f"{what}: waits", held)
        time.sleep(0.2)   # (uwc has to hear that the mouse is asked for, which nothing shows)
    was = where()
    start_of("drag pan")
    used("ctrl", 4)
    stays("the wheel is no button to hold", lambda: (held(), theirs()), (True, at_first), 0.3)
    picture("mousebinds")
    used("super", 1, 30)
    check("Super and the left button: it is asked, that moves windows", held, False)
    stays("which did not happen", where, was, 0.3)
    press("Escape", "Return")
    check("again", held)
    time.sleep(0.2)
    used("ctrl", 3)
    check("in uwc's config", lambda: "Ctrl+MouseRight { drag-pan; }\n    Mod+MouseMiddle { none; }" in theirs())
    check("uwc knows", lambda: of("drag-pan"), ["Ctrl+MouseRight"])
    check("and has the keys", held, False)
    press("Delete")
    check("as it comes", theirs, at_first)
    start_of("view back")
    used("ctrl", 5)
    check("on the wheel", lambda: "Ctrl+WheelDown" in of("view-back"))
    check("no longer waits", held, False)
    press("ctrl+z")
    check("undone", theirs, at_first)
    time.sleep(0.5)   # (a wheel that turns on after it was picked does nothing until it rests: uwc has 400 ms for that)
    move(640, 401), used("super", 5)
    check("the mouse is uwc's again", lambda: zoomed() < 1)
    uwc("zoom 1"), uwc("panto 0 0")
    start_of("resize window left mode")
    press("b")
    check("a letter alone, in a mode", lambda: of("resize-window left", "resize")[:1], ["B"])
    check("the others are still there", lambda: (of("resize-window right", "resize"), of("leave-mode", "resize")), (["L", "Right"], ["Return"]))
    picture("mousebinds-mode")
    check("the keys are uwc's again", held, False)
    press("Delete")
    check("the mode as it comes", theirs, at_first)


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


ALL = [shows, clicks, canvas, launcher, controls, media, light, notes, private, lists, tools, shots, reading, reminders, rules, presets, clipboard, choose, lock, monitors, plugging, greet, greetfont, idle, power, again, config, language, wallpaper, extras, game, marks, drawing, tasks, keys, replaced, settings, fixed, binds, mousebinds, scale]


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
