"""SW-71 observation only. No credentials, desktop capture or input after lock."""
from contextlib import ExitStack, contextmanager
import time

from run import Node, machine, media, ports
from scenarios import require, verify_codes, wait_for

ACTIVE_SECONDS = 60
SAVER_SECONDS = 40
LOCK_SECONDS = 12


@contextmanager
def guests():
    network = ports()
    with ExitStack() as stack:
        machines = []
        for n in (10, 11):
            media(n, False)
            _, qmp, send, read = stack.enter_context(machine(n, network, capture_failure=False))
            machines.append((n, send, read, qmp))
        yield [Node(*args) for args in machines]


def is_locked(snapshot):
    status = snapshot.get("locked")
    require(type(status) is bool, "Unknown Windows lock state")
    return status


def locked(host):
    return is_locked(host("session"))


def confirm_lock(host):
    wait_for(lambda: locked(host), LOCK_SECONDS)


def verify_timer(snapshot):
    require(snapshot.get("timer") == [1, 1, 15], "Unexpected Windows screen saver settings")


def idle_control(host):
    # On Windows 10 the secure saver can run while WTS still reports unlocked.
    # Dismiss only that saver, never send another event once a lock is observed.
    until = time.monotonic() + SAVER_SECONDS
    while time.monotonic() < until:
        state = host("session")
        if is_locked(state):
            print("Lock confirmed without dismissing saver", flush=True)
            return
        verify_timer(state)
        idle = state.get("idle_seconds")
        if state.get("saver_running") == 1 and type(idle) is int and 30 <= idle < ACTIVE_SECONDS:
            host.event("rel", axis="y", value=8)
            confirm_lock(host)
            print("Lock confirmed after dismissing secure saver", flush=True)
            return
        time.sleep(.25)
    raise TimeoutError("No confirmed lock or secure saver on idle")


def activity(host, target, seconds):
    """Confirm actual delivery to the chosen side throughout the active interval."""
    def position():
        source = host("session")
        if is_locked(source):
            return None
        point = source if host is target else target()
        require(type(point.get("y")) is int, "No valid cursor position")
        return point["y"]

    until = time.monotonic() + seconds
    while time.monotonic() < until:
        y = position()
        if y is None or locked(host):
            return True
        host.event("rel", axis="y", value=8 if y < 300 else -8)
        def moved():
            nonlocal current
            current = position()
            return current != y
        current = y
        try:
            wait_for(moved, 3)
        except TimeoutError:
            if locked(host):
                return True
            raise AssertionError("Pointer stopped on the selected side") from None
        if current is None:
            return True
        time.sleep(.5)
    return locked(host)


def assert_paused(host, client, before):
    def paused():
        a, b = host("session"), client()
        return (is_locked(a) and not a["managed"] and a["running"]
                and all(s["peers"] == 1 and not s["send"] and not s["receive"] for s in (a, b))
                and a["generation"] == b["mirror"] and a["generation"] > before
                and not b["shift"] and not b["button"])
    wait_for(paused, 6)


def connect(host, client):
    host("host")
    client("client")
    # These scenarios start immediately after two cold boots, before desktop services settle.
    print("Awaiting discovery and pairing", flush=True)
    wait_for(lambda: host()["code"] and client()["code"], 60)
    verify_codes(host()["code"], client()["code"])
    client("yes")
    host("yes")
    print("Awaiting both screen inventories", flush=True)
    wait_for(lambda: all(node()["screens"] for node in (host, client)))
    for node in (host, client):
        node("mode 0")
        node("center")
    host("layout")
    print("Awaiting the applied preset and clipboard policy", flush=True)
    wait_for(lambda: host()["display_ok"] is True and host()["managed"] and all(
        s["send"] and s["receive"] for s in (host(), client())))


def observe_client(host, client):
    connect(host, client)
    before = client()["connection"]
    require(not locked(client), "Expected unlocked client")
    client("manual_lock")
    confirm_lock(client)

    def paused():
        a, b = host(), client("session")
        return (is_locked(b) and not a["managed"] and
                all(s["peers"] == 1 and not s["send"] and not s["receive"] for s in (a,b)))

    wait_for(paused, 12)
    require(client()["connection"] == before, "Client lock lost QUIC")
    host.qmp("set_link", {"name":"nic", "up":False})
    try:
        wait_for(lambda: not host()["peers"] and not client()["peers"], 15)
    finally:
        host.qmp("set_link", {"name":"nic", "up":True})
    wait_for(paused, 60)
    require(client()["connection"] != before, "Client did not reconnect while locked")


def observe(host, client, remote, automatic):
    connect(host, client)
    before = host()["generation"]
    connection = host()["connection"]
    require(not locked(host), "Expected unlocked host")
    print("Checking local pointer motion before the transition", flush=True)
    require(not activity(host, host, 1), "Locked before the transition")
    if remote:
        print("Awaiting remote pointer entry", flush=True)
        host("edge")
        time.sleep(.25)
        for _ in range(6):
            host.event("rel", axis="x", value=6)
            time.sleep(.08)
        wait_for(lambda: client()["x"] < 350, 5)
    target = client if remote else host
    require(not activity(host, target, 2), "Host locked during setup")
    if automatic:
        verify_timer(host("idle_lock"))
        during_motion = activity(host, target, ACTIVE_SECONDS)
        print("Locked during motion:", during_motion, flush=True)
        if not during_motion:
            # Positive control: prove this same configuration really locks on idle.
            try:
                idle_control(host)
            except TimeoutError:
                status = host("session")
                print("Inconclusive: settings, saver running, seconds idle:",
                      status.get("timer"), status.get("saver_running"), status.get("idle_seconds"))
                raise
    else:
        if remote:
            host.event("key", key={"type": "qcode", "data": "shift"}, down=True)
            host.event("btn", button="left", down=True)
            wait_for(lambda: client()["shift"] and client()["button"], 4)
        host("manual_lock")
        confirm_lock(host)
    assert_paused(host, client, before)
    require(host()["selected"] and host()["connection"] == connection, "Lock lost session or preset")
    if remote and not automatic:
        host.qmp("set_link", {"name":"nic", "up":False})
        try:
            wait_for(lambda: not host()["peers"] and not client()["peers"], 15)
        finally:
            host.qmp("set_link", {"name":"nic", "up":True})
        wait_for(lambda: host()["peers"] and client()["peers"] and host()["screens"], 45)
        assert_paused(host, client, 0)
        require(host()["connection"] != connection and host()["selected"],
                "No new trusted connection while locked")
        print("Reconnected while Windows remained locked", flush=True)
    require(not locked(client), "Client locked unexpectedly")
    print("Host locked, input released, clipboard paused and peers present", flush=True)


def run_cases(record=lambda case: None):
    incomplete = []
    for automatic in (True, False):
        for remote in (True, False):
            print("Automatic:", automatic, "pointer on client:", remote, flush=True)
            case = {"host": True, "automatic": automatic, "remote": remote, "status":"failed"}
            try:
                with guests() as (host, client):
                    observe(host, client, remote, automatic)
                case["status"] = "passed"
            except (TimeoutError, AssertionError) as error:
                import traceback
                frames = traceback.extract_tb(error.__traceback__)
                case["line"] = next((f.lineno for f in reversed(frames)
                                     if f.filename == __file__), 0)
                print("Inconclusive at line", case["line"], str(error), flush=True)
                incomplete.append((automatic, remote))
            finally:
                record(case)
    require(not incomplete, f"Inconclusive (automatic, remote): {incomplete}")


if __name__ == "__main__":
    from run import begin_report, ROOT
    import json
    report = ROOT / "artifacts/pair-lock.json"
    result = begin_report(report, True)
    def save(status):
        result["status"] = status
        report.write_text(json.dumps(result, indent=2), encoding="utf-8")
    def record(case):
        result["tests"].append(case)
        save("running")
    try:
        host_failure = None
        try:
            run_cases(record)
        except AssertionError as error:
            host_failure = error
        print("Client lock and trusted reconnect", flush=True)
        client_case = {"host":False, "status":"failed"}
        try:
            with guests() as (host, client):
                observe_client(host, client)
            client_case["status"] = "passed"
        finally:
            record(client_case)
        if host_failure:
            raise host_failure
    except BaseException:
        save("failed")
        raise
    save("passed")
