"""Black-box assertions for two Switchly services. Never persist protocol payloads."""
import time
from itertools import product


def require(condition, reason):
    if not condition:
        raise AssertionError(reason)


def unchanged(old, new):
    return old["content"] == new["content"] and old["sequence"] == new["sequence"]


def permissions(a, b):
    return a in (0, 1) and b in (0, 2), b in (0, 1) and a in (0, 2)


def verify_codes(a, b):
    require(a and a == b, "Pairing challenges differ or are absent")


def wait_for(predicate, timeout=25):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if predicate():
            return
        time.sleep(.12)
    raise TimeoutError("Condition did not become true in time")


def verify_loss_timing(state):
    route, restore = state.get("input_ms"), state.get("restore_ms")
    require(type(route) is int and type(restore) is int and 0 <= route < restore <= 500,
            "Local input must precede display restoration within 500 ms")


def config_probe(guest):
    value = guest("config").get("ccd")
    require(value in ("verified","inventory","validate","apply","mismatch"), "Invalid display probe result")
    return value


def picker_baseline(host):
    """Single-display control. Only categorical results cross the serial port."""
    def expect(command, expected, managed=True):
        def complete(state):
            require(state["managed"] == managed, f"Unexpected route at {command}")
            if state["picker"] == "pending":
                return False
            require(state["picker"] == expected, f"Picker failed at {command}")
            return True
        if not complete(host(command)):
            wait_for(lambda: complete(host()))
    expect("pick", "primary", managed=False)
    expect("layout", "primary")
    expect("pick_cancel", "cancelled")
    expect("pick", "primary")
    expect("pick_ok", "accepted")


def game_capture(host, client, mode):
    """Turn against the seam while the foreground window owns the mouse."""
    host("center")
    host("game " + mode)
    try:
        wait_for(lambda: host()["game"]["active"], 5)
        wait_for(lambda: host()["shown"] == (mode == "clip"), 5)
        initial = client()
        require(not initial["shown"], "Client already active before game")
        for _ in range(6):
            host.event("rel", axis="x", value=6)
            time.sleep(.08)
        key = {"type": "qcode", "data": "f8"}
        host.event("key", key=key, down=True)
        host.event("btn", button="left", down=True)
        try:
            wait_for(lambda: (host()["button"] or client()["button"]), 4)
            local, remote = host(), client()
            require(not any(remote[k] for k in ("shown", "button", "f8"))
                    and all(remote[k] == initial[k] for k in ("x", "y")),
                    f"Game leaked to client (raw turn={local['game']['turn']}, "
                    f"remote button={remote['button']}, remote key={remote['f8']})")
            require(local["managed"] and local["f8"] and local["button"], "Lost local controls")
            def received():
                game = host()["game"]
                return game["active"] and game["turn"] and game["click"] and game["key"]
            wait_for(received, 4)
        finally:
            host.event("btn", button="left", down=False)
            host.event("key", key=key, down=False)
        wait_for(lambda: not any(p()[k] for p in (host, client) for k in ("f8", "button")), 4)
    finally:
        host("menu")
    wait_for(lambda: not host()["game"]["active"] and host()["shown"], 5)


def repeat_entry(host, client):
    """Click the edit control immediately on re-entry at its parked edge pixel."""
    def edge(shown):
        state = client()
        return state["shown"] == shown and (state["x"], state["y"]) == (0, 220)

    # Leave from the entry pixel itself. A longer traversal can skip x=0.
    host("edge")
    host.event("rel", axis="x", value=6)
    wait_for(lambda: edge(True) and not host()["shown"], 5)
    host.event("rel", axis="x", value=-12)
    wait_for(lambda: edge(False) and host()["shown"], 5)
    client("reset_click")
    host("edge")
    host.event("rel", axis="x", value=6)
    host.event("btn", down=True, button="left")
    try:
        wait_for(lambda: client()["clicked"] and client()["button"] and edge(True), 4)
    finally:
        host.event("btn", down=False, button="left")
    wait_for(lambda: not client()["button"], 4)
    for _ in range(4):
        host.event("rel", axis="x", value=-12)
        time.sleep(.08)
    wait_for(lambda: host()["shown"] and not client()["shown"], 5)
    # A separate physical movement on the idle guest must remain available.
    client.event("rel", axis="x", value=12)
    wait_for(lambda: client()["shown"], 4)


def displaced_pointer(host, client):
    """Keep the client selected while a preset and Windows move the host cursor."""
    def move(axis, delta):
        host.event("rel", axis=axis, value=delta)
        time.sleep(.08)

    client("center")
    host("edge")
    for _ in range(5):
        move("x", 6)
    wait_for(lambda: 0 < client()["x"] < 200, 5)
    host("layout left")
    time.sleep(.25)
    # Simulate Windows relocating the hidden host cursor after the route update.
    shift = {"type":"qcode", "data":"shift"}
    host.event("key", key=shift, down=True)
    try:
        wait_for(lambda: client()["shift"], 4)
        require(host("displace")["x"] == 0, "Host cursor did not move to the left edge")
        for _ in range(6):
            move("x", -12)
    finally:
        host.event("key", key=shift, down=False)
    wait_for(lambda: not client()["shift"] and not host()["shift"], 4)
    wait_for(lambda: client()["x"] == 0, 5)
    y = client()["y"]
    move("y", 12)
    wait_for(lambda: client()["y"] > y, 5)
    for _ in range(3):
        move("x", 6)
    try:
        wait_for(lambda: client()["x"] > 0, 5)
    except TimeoutError as error:
        raise AssertionError("Remote pointer stuck on the left edge after preset change") from error
    host("layout")
    time.sleep(.25)
    for _ in range(10):
        move("x", -12)
    key = {"type":"qcode", "data":"f8"}
    host.event("key", key=key, down=True)
    try:
        wait_for(lambda: host()["f8"] and not client()["f8"], 4)
    finally:
        host.event("key", key=key, down=False)
    wait_for(lambda: not host()["f8"], 4)


def pair(a, b, report, vm):
    def step(label):
        report(label)

    def linked():
        return all(p()["peers"] == 1 and p()["screens"] > 0 for p in (a, b))

    def split():
        return all(p()["peers"] == 0 for p in (a, b))

    def requests():
        wait_for(lambda: a()["code"] and b()["code"])
        verify_codes(a()["code"], b()["code"])
        require(split(), "Access before approval")

    def accept():
        requests()
        b("yes")
        time.sleep(.45)
        require(split(), "One-sided approval")
        a("yes")
        wait_for(linked)
        require(all(p()["trusted"] == 1 for p in (a, b)), "Lost trust")

    def reconnect():
        wait_for(linked, 45)
        require(all(not p()["code"] for p in (a, b)), "Repeated approval")

    def check_policy(ab, ba):
        def agreed():
            x, y = a(), b()
            return (x["peers"] == y["peers"] == 1 and x["generation"] > 0
                    and x["generation"] == y["mirror"]
                    and x["send"] == y["receive"] == ab
                    and y["send"] == x["receive"] == ba)
        wait_for(agreed, 8)

    def pause_cycle():
        step("host lock pauses routing and both clipboard directions without disconnect")
        a("mode 0")
        b("mode 0")
        check_policy(True, True)
        before = a()
        if vm:
            b("center")
            a("edge")
            time.sleep(.25)
            for _ in range(6):
                a.event("rel", axis="x", value=6)
                time.sleep(.08)
            wait_for(lambda: b()["x"] < 350, 5)
            a.event("key", key={"type":"qcode","data":"shift"}, down=True)
            a.event("btn", button="left", down=True)
            wait_for(lambda: b()["shift"] and b()["button"], 4)
        a("pause_session")
        check_policy(False, False)
        paused = a("pause_session")
        require(not paused["managed"] and paused["selected"] and paused["running"]
                and paused["connection"] == before["connection"], "Lock changed role or connection")
        require(paused["generation"] > before["generation"], "Old clipboard generation")
        if vm:
            wait_for(lambda: not b()["shift"] and not b()["button"], 4)
            a.event("btn", button="left", down=False)
            a.event("key", key={"type":"qcode","data":"shift"}, down=False)
            a("text 90")
            b("text 91")
            a("edge")
            a.event("rel", axis="x", value=10)
            a.event("key", key={"type":"qcode","data":"f8"}, down=True)
            try:
                wait_for(lambda: a()["f8"], 3)
                require(not b()["f8"], "Client still receiving input")
            finally:
                a.event("key", key={"type":"qcode","data":"f8"}, down=False)
            a("center")
            time.sleep(.6)
            require(a()["content"] == 90 and b()["content"] == 91, "Clipboard leaked on lock")
        step("resume locally with saved preset and new clipboard changes only")
        if not vm:
            a("desktop_unavailable")
            a("resume_session")
            require(not a()["managed"] and linked(), "Unavailable desktop dropped the session")
            check_policy(False, False)
            a("desktop_ready")
        a("resume_session")
        check_policy(True, True)
        resumed = a()
        require(resumed["selected"] and resumed["managed"] and
                resumed["connection"] == before["connection"] and
                resumed["generation"] != paused["generation"], "Resume lost preset or connection")
        if vm:
            time.sleep(.6)
            require(a()["content"] == 90 and b()["content"] == 91, "Stale clipboard replayed")
            a.event("key", key={"type":"qcode","data":"f8"}, down=True)
            try:
                wait_for(lambda: a()["f8"], 3)
                require(not b()["f8"], "Automatic remote return")
            finally:
                a.event("key", key={"type":"qcode","data":"f8"}, down=False)
            a("text 92")
            wait_for(lambda: b()["content"] == 92)
            b("text 93")
            wait_for(lambda: a()["content"] == 93)
            b("center")
            a("edge")
            time.sleep(.25)
            for _ in range(6):
                a.event("rel", axis="x", value=6)
                time.sleep(.08)
            wait_for(lambda: b()["x"] < 350, 5)
        step("trusted reconnect during pause cannot resume clipboard or input")
        a("pause_session")
        check_policy(False, False)
        if vm:
            a.qmp("set_link", {"name":"nic", "up":False})
            try:
                wait_for(split, 15)
            finally:
                a.qmp("set_link", {"name":"nic", "up":True})
        else:
            b("stop")
            wait_for(split)
            b("start")
        reconnect()
        check_policy(False, False)
        require(not a()["managed"] and a()["selected"]
                and a()["connection"] != before["connection"], "Reconnected into active mode")
        a("resume_session")
        check_policy(True, True)
        require(a()["managed"] and a()["selected"], "Resume after reconnect failed")
        step("revoked trust stays revoked through host unlock")
        a("pause_session")
        check_policy(False, False)
        a("revoke")
        wait_for(split)
        requests()
        require(a()["trusted"] == 0 and not a()["managed"], "Trust survived revocation")
        a("resume_session")
        require(split() and a()["trusted"] == 0 and not a()["send"] and not a()["receive"],
                "Revoked peer rejoined")
        a("no")
        wait_for(lambda: not a()["code"] and not b()["code"])
        a("stop")
        a("start")
        accept()
        a("layout")
        check_policy(True, True)

    step("clean profiles, invalid target and no role")
    for p in (a,b):
        p("empty")
        require(not p()["running"] and p()["trusted"] == 0 and not p()["managed"], "Dirty profile")
    step("client waits while host is absent")
    b("client")
    time.sleep(2.3)
    require(not b()["code"] and split(), "Phantom host")
    step("discovery and rejection by host")
    a("host")
    requests()
    b("yes")
    a("no")
    wait_for(lambda: not a()["code"] and not b()["code"])
    require(split() and not a()["trusted"] and not b()["trusted"], "Rejected but trusted")
    step("rejection by client")
    requests()
    a("yes")
    b("no")
    wait_for(lambda: not a()["code"] and not b()["code"])
    require(split() and not a()["trusted"] and not b()["trusted"], "Rejected but trusted")
    step("matching code, both approvals, screen inventory")
    accept()
    step("second logical client joins and leaves without dropping the first")
    b("extra")
    wait_for(lambda: b()["extra_code"] and a()["code"])
    verify_codes(b()["extra_code"],a()["code"])
    b("extra_yes")
    a("yes")
    wait_for(lambda: a()["peers"] == 2 and b()["extra_linked"])
    if not vm:
        step("two active clients, secondary without display owner refuses independently")
        wait_for(lambda: a()["extra_screens"])
        a("layout both")
        wait_for(lambda: a()["main_ok"] and a()["extra_refused"] and
                 a()["local_active"] == b()["local_active"] == 1)
        require(a()["managed"] and b()["peers"] == 1, "One refusal disabled the primary")
    b("extra_stop")
    wait_for(linked)
    if not vm:
        step("first client stays active after secondary leaves, clear restores both PCs")
        require(a()["managed"] and a()["local_active"] == 1, "Partial exit restored host")
        a("clear")
        wait_for(lambda: not a()["managed"] and
                 a()["local_active"] == b()["local_active"] == 2)
    require(a()["trusted"] == 2 and b()["trusted"] == 1, "Wrong trusted identities")
    a("forget_extra")
    require(a()["trusted"] == 1 and linked(), "Wrong peer revoked")
    step("reject live role change and duplicate start")
    for p in (a, b):
        p("invalid")
    require(linked(), "Interrupted by invalid configuration")
    step("no preset prevents transfers")
    check_policy(False, False)
    if vm:
        # Cold guests can start with no cursor until their first mouse event.
        for node in (a, b):
            node("center")
            node.event("rel", axis="x", value=6)
        wait_for(lambda: a()["shown"] and b()["shown"], 5)
        a("text 1")
        b("text 2")
        time.sleep(.6)
        require(a()["content"] == 1 and b()["content"] == 2, "Clipboard leaked")
    step("activate layout without copying previous data" +
         (" and check Windows 10 folder picker before and after" if vm else ""))
    if vm:
        picker_baseline(a)
    else:
        a("layout")
    check_policy(True, True)
    require(a()["managed"], "Capture did not start")
    step("client applies selection and confirms actual screens")
    wait_for(lambda: a()["display_ok"] is True, 15)
    if vm:
        time.sleep(.6)
        require(a()["content"] == 1 and b()["content"] == 2, "Old content sent")
    if not vm:
        def selected(number):
            return all(s["primary"] == number and s["local_active"] == 1 and s["available"] == 2
                       for s in (a(),b())) and a()["display_ok"] is True
        step("two monitors per PC, failed client, host keeps selection, reconnect retries")
        wait_for(lambda: selected(1))
        b("reject_once")
        a("layout second")
        wait_for(lambda: a()["display_ok"] is False and a()["primary"] == 2)
        require(b()["primary"] == 1 and linked(), "Partial rejection altered another PC")
        b("stop")
        wait_for(split)
        wait_for(lambda: all(n()["local_active"] == 2 for n in (a,b)))
        b("reject_once")
        b("start")
        reconnect()
        step("second refusal on reconnect is stable until the next connection")
        wait_for(lambda: a()["display_ok"] is False and a()["primary"] == 2)
        time.sleep(.65)
        require(b()["local_active"] == 2 and a()["display_ok"] is False, "Repeated selection")
        b("stop")
        wait_for(split)
        b("start")
        reconnect()
        wait_for(lambda: selected(2))
        a("layout")
        wait_for(lambda: selected(1))
        check_policy(True, True)
    step("identify remote display" if vm else "send identify without disconnect")
    a("identify")
    if vm:
        wait_for(lambda: b()["label"], 4)
        wait_for(lambda: not b()["label"], 10)
    require(linked(), "Identify broke connection")
    for left, right in product(range(4), repeat=2):
        step(f"clipboard {left}/{right} " + ("both transfers" if vm else "policy only"))
        a(f"mode {left}")
        b(f"mode {right}")
        allowed = permissions(left, right)
        check_policy(*allowed)
        if not vm:
            continue
        for i, (sender, target) in enumerate(((a, b), (b, a))):
            value = 10 + left*8 + right*2 + i
            for fixture, expected in ((f"text {value}",value),(f"image {value}",-value)):
                old = target()
                require(old["content"] is not None and old["content"] != expected, "Missing or stale fixture")
                sender(fixture)
                if allowed[i]:
                    wait_for(lambda: target()["content"] == expected, 6)
                else:
                    time.sleep(.55)
                    require(unchanged(old,target()), "Forbidden direction")
                require(sender()["content"] == expected and linked(), "Echo or disconnect")
    if vm:
        step("bitmap, unicode and no echo")
        a("mode 0")
        b("mode 0")
        check_policy(True, True)
        for x, y in ((a, b), (b, a)):
            x("image")
            wait_for(lambda: y()["content"] == -1, 8)
            seq = x()["sequence"], y()["sequence"]
            time.sleep(.6)
            require(seq == (x()["sequence"], y()["sequence"]), "Bitmap loop")
            y("text 80")
            wait_for(lambda: x()["content"] == 80, 8)
            seq = x()["sequence"], y()["sequence"]
            time.sleep(.6)
            require(seq == (x()["sequence"], y()["sequence"]), "Clipboard loop")
    if vm:
        step("file and directory drops are ignored")
        for item in ("file","folder"):
            old=b()
            a(item)
            time.sleep(.75)
            require(old["content"] == 80 and unchanged(old,b()), "File or directory drop forwarded")
        for mode in ("hidden", "clip"):
            step(f"game keeps raw motion, click and key on host ({mode})")
            game_capture(a, b, mode)
        step("real pointer crosses edge, remote key and button, return")
        a("center")
        a.event("rel", axis="x", value=6)
        wait_for(lambda: a()["shown"], 5)
        initial = a()["shown"], b()["shown"]
        remote, returned = a.cross(b)
        wait_for(lambda: a()["returned"] and b()["left"])
        step("one visible pointer on activation, over edit controls and after return")
        observed = initial, remote, returned
        require(observed == ((True, False), (False, True), (True, False)),
                f"Cursor visibility (host, client) before, during and after crossing: {observed}")
        step("first click at the parked pixel and independent client motion")
        repeat_entry(a, b)
        step("remote pointer escapes left edge after preset change and host cursor relocation")
        displaced_pointer(a, b)
        step("abrupt network loss with held key and reconnect")
        a.cross(b, disconnect=True)
        measured = a()
        step(f"host route local in {measured['input_ms']} ms, restore requested in {measured['restore_ms']} ms from loss poll")
        verify_loss_timing(measured)
        reconnect()
        wait_for(lambda: all(p()["lost"] and p()["restored"] for p in (a,b)))
        check_policy(True, True)
        step("Pause returns control and stops the host")
        a.event("key", key={"type":"qcode", "data":"pause"}, down=True)
        a.event("key", key={"type":"qcode", "data":"pause"}, down=False)
        wait_for(lambda: split() and not a()["managed"] and not a()["running"])
        wait_for(lambda: a()["shown"] and b()["shown"], 5)
        a("start")
        reconnect()
    pause_cycle()
    step("client desktop unavailable pauses input and clipboard but preserves QUIC")
    connection = b()["connection"]
    b("pause_session")
    check_policy(False, False)
    wait_for(lambda: not a()["managed"])
    require(linked() and b()["connection"] == connection, "Client pause dropped QUIC")
    b("resume_session")
    check_policy(True, True)
    wait_for(lambda: a()["managed"])
    require(b()["connection"] == connection, "Unlock needed a new connection")
    step("fast client pause and resume replace the route even between network polls")
    previous = b()["generation"]
    if vm:
        b("center")
        a("edge")
        time.sleep(.25)
        for _ in range(6):
            a.event("rel", axis="x", value=6)
            time.sleep(.08)
        wait_for(lambda: b()["x"] < 350, 5)
        a.event("key", key={"type":"qcode","data":"shift"}, down=True)
        a.event("btn", button="left", down=True)
        wait_for(lambda: b()["shift"] and b()["button"], 4)
    b("cycle_session")
    check_policy(True, True)
    wait_for(lambda: a()["managed"] and b()["generation"] > previous)
    require(b()["connection"] == connection, "Fast pause lost QUIC")
    if vm:
        wait_for(lambda: not b()["shift"] and not b()["button"], 4)
        a.event("btn", button="left", down=False)
        a.event("key", key={"type":"qcode","data":"shift"}, down=False)
        wait_for(lambda: a()["shown"] and not b()["shown"], 5)
        a.event("key", key={"type":"qcode","data":"f8"}, down=True)
        try:
            wait_for(lambda: a()["f8"] and not b()["f8"], 4)
        finally:
            a.event("key", key={"type":"qcode","data":"f8"}, down=False)
    step("exclude peer from active layout")
    a("clear")
    check_policy(False, False)
    if vm:
        wait_for(lambda: a()["shown"] and b()["shown"], 5)
        b("text 82")
        time.sleep(.55)
        require(a()["content"] != 82, "Inactive peer wrote clipboard")
    step("client suspend and resume")
    b("sleep")
    wait_for(split)
    b("wake")
    reconnect()
    step("host suspend and client retry")
    a("sleep")
    wait_for(split)
    a("wake")
    reconnect()
    step("host disconnect blocks retry until role restart")
    a("disconnect")
    wait_for(split)
    time.sleep(5)
    require(split() and not a()["code"], "Unexpected rejoin")
    a("stop")
    a("start")
    reconnect()
    step("client disconnect stops retries")
    b("disconnect")
    wait_for(split)
    time.sleep(3.4)
    require(not b()["running"] and split(), "Client kept running")
    step("restart services from DPAPI stores and reconnect by saved pin")
    a("reload")
    b("reload")
    require(b()["pinned"] and all(p()["trusted"] == 1 for p in (a, b)), "Lost pin")
    a("start")
    b("start")
    reconnect()
    step("saved pin recognizes renamed host")
    a("stop")
    wait_for(split)
    a("rename")
    reconnect()
    require(b()["renamed"], "Saved target did not follow pinned identity")
    a("stop")
    wait_for(split)
    a("host")
    reconnect()
    step("revoke client trust and require both confirmations again")
    b("revoke")
    wait_for(split)
    require(b()["trusted"] == 0, "Trust not revoked")
    b("start")
    accept()
    step("swap roles, reconnect and transfer" +
         (" and check Windows 11 folder picker before and after activation" if vm else ""))
    for p in (a, b):
        p("stop")
    b("host")
    a("client")
    reconnect()
    if vm:
        picker_baseline(b)
        wait_for(lambda: b()["shown"] and not a()["shown"], 5)
    else:
        b("layout")
    check_policy(True, True)
    step("reversed roles confirm the saved display selection")
    wait_for(lambda: b()["display_ok"] is True, 15)
    if vm:
        b("text 90")
        wait_for(lambda: a()["content"] == 90)
        for mode in ("hidden", "clip"):
            step(f"Windows 11 host keeps game controls and releases the edge ({mode})")
            game_capture(b, a, mode)
            b.event("rel", axis="x", value=6)
            wait_for(lambda: a()["shown"] and not b()["shown"], 5)
            b.event("rel", axis="x", value=-12)
            wait_for(lambda: b()["shown"] and not a()["shown"], 5)
    step("revoke on host and re-pair after restart")
    b("revoke")
    wait_for(split)
    b("stop")
    b("start")
    accept()
    step("replacement host with same name cannot inherit trust")
    b("stop")
    wait_for(split)
    b("replacement")
    wait_for(lambda: a()["hosts"] > 0)
    time.sleep(6)
    require(split() and not a()["code"] and not b()["code"], "Pin did not isolate replacement")
    a("stop")
    a("client")
    requests()
    a("no")
    step("orderly shutdown")
    a("stop")
    b("stop")
    require(split() and not a()["running"] and not b()["running"], "Dirty shutdown")

def installed(result, expected, setup, graphics=False):
    return ((graphics or result.get("clean") is True)
            and result["installed"] and result["hash"] == expected
            and result["restored"] and result["setup"] == setup)


def moved(origin, end, start_mouse, end_mouse, drag):
    motion = [b-a for a,b in zip(start_mouse,end_mouse)]
    if motion[0] < 20:
        return False
    travel = [b-a for a,b in zip(origin,end)]
    if not drag:
        return travel == [0,0]
    return all(abs(a-b) <= 3 for a,b in zip(motion,travel))


def dismiss_guest_prompt(node):
    # Cancel the guest's first-run firewall prompt. Never grant network access.
    for down in (True, False):
        node.event("key",key={"type":"qcode","data":"esc"},down=down)
        time.sleep(.15)
    time.sleep(.7)


def has_logo(frame, origin):
    # QMP PPM at 100% scaling. Both normal and dimmed variants of the blue mark.
    magic, size, depth, pixels = frame.split(b"\n",3)
    width,height=map(int,size.split())
    require(magic==b"P6" and depth==b"255" and len(pixels)==width*height*3, "Invalid frame")
    x,y=origin
    if x<0 or y<0 or x+58>width or y+58>height:
        return False
    ink=0
    for row in range(y+24,y+58):
        for col in range(x+19,x+58):
            k=(row*width+col)*3
            r,g,b=pixels[k:k+3]
            ink+= b>g>r and b-r>=14
    return 150 <= ink <= 600


def window_drag(node):
    node("window")
    wait_for(lambda: node().get("window"), 90)
    time.sleep(5)
    dismiss_guest_prompt(node)
    node("position")
    wait_for(lambda: has_logo(node.frame(),node()["window"]), 45)
    time.sleep(.6)
    results = {}
    for part in ("header","logo","role"):
        before = node("point "+part)
        time.sleep(.25)
        node.event("btn",down=True,button="left")
        try:
            wait_for(lambda: node()["button"], 4)
            time.sleep(.15)
            for _ in range(10):
                node.event("rel",axis="x",value=6)
                time.sleep(.07)
        finally:
            node.event("btn",down=False,button="left")
        wait_for(lambda: not node()["button"], 4)
        time.sleep(.4)
        after=node()
        print(part,"window dx",after["window"][0]-before["window"][0],
              "mouse dx",after["x"]-before["x"],flush=True)
        results[part] = moved(before["window"],after["window"],
                              [before["x"],before["y"]],[after["x"],after["y"]],part!="role")
    return results
