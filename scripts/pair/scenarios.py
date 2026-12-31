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
    b("extra_stop")
    wait_for(linked)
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
        a("text 1")
        b("text 2")
        time.sleep(.6)
        require(a()["content"] == 1 and b()["content"] == 2, "Clipboard leaked")
    step("activate layout without copying previous data")
    a("layout")
    check_policy(True, True)
    require(a()["managed"], "Capture did not start")
    if vm:
        time.sleep(.6)
        require(a()["content"] == 1 and b()["content"] == 2, "Old content sent")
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
        step("real pointer crosses edge, remote key and button, return")
        a.cross(b)
        wait_for(lambda: a()["returned"] and b()["left"])
        step("abrupt network loss with held key and reconnect")
        a.cross(b, disconnect=True)
        reconnect()
        wait_for(lambda: all(p()["lost"] and p()["restored"] for p in (a,b)))
        check_policy(True, True)
        step("Pause returns control and stops the host")
        a.event("key", key={"type":"qcode", "data":"pause"}, down=True)
        a.event("key", key={"type":"qcode", "data":"pause"}, down=False)
        wait_for(lambda: split() and not a()["managed"] and not a()["running"])
        a("start")
        reconnect()
    pause_cycle()
    step("exclude peer from active layout")
    a("clear")
    check_policy(False, False)
    if vm:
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
    step("swap roles, reconnect and transfer")
    for p in (a, b):
        p("stop")
    b("host")
    a("client")
    reconnect()
    b("layout")
    check_policy(True, True)
    if vm:
        b("text 90")
        wait_for(lambda: a()["content"] == 90)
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
