"""Build gate for local processes and a pair of Windows guests."""
import argparse
from datetime import datetime, timezone
import tomllib
from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
import queue
import socket
import subprocess as sp
import tempfile
import threading
import time

from lab import ROOT, LAB, disk, media, vm_args, prepare, staging, check_space, digest, graphics_runtime
from scenarios import window_drag, installed, pair, wait_for, require, config_probe


def serial_reader(conn):
    # A blocked socket.makefile reader can prevent shutdown on Windows.
    pending = bytearray()

    def read(timeout=12):
        until = time.monotonic()+timeout
        while b"\n" not in pending:
            remaining = until-time.monotonic()
            if remaining <= 0:
                raise TimeoutError("Serial timeout")
            conn.settimeout(remaining)
            buf = conn.recv(4096)
            if not buf:
                raise RuntimeError("Guest closed serial port")
            pending.extend(buf)
            require(len(pending) <= 16384, "Serial response too large")
        first, _, tail = pending.partition(b"\n")
        pending[:] = tail
        return bytes(first.strip())
    return read


def lines(stream):
    # Separate reader per pipe so a stalled guest always hits a deadline.
    data = queue.Queue()
    def pump():
        try:
            for line in stream:
                data.put(line.strip())
        except (ConnectionError, ValueError):
            # QEMU closes the virtual serial channel on power-off.
            pass
        finally:
            data.put(None)
    threading.Thread(target=pump, daemon=True).start()

    def read(timeout=12):
        try:
            line = data.get(timeout=timeout)
        except queue.Empty:
            raise TimeoutError("No reply from node") from None
        if line is None:
            raise RuntimeError("Node stopped")
        return line
    return read


class Node:
    def __init__(self, node, send, read, qmp=None):
        self.node = node
        self.send = send
        self.read = read
        self.qmp = qmp
        # Two cold Windows boots can overlap on one mechanical disk.
        require(read(1800 if qmp else 30) == f"SWNODE {node}".encode(), "Wrong node")

    def __call__(self, command="state"):
        self.send((command+"\n").encode())
        return json.loads(self.read(1100 if command=="desktop" else 12))

    def frame(self):
        path = LAB / f"caption{self.node}.ppm"
        self.qmp("screendump", {"filename":path.name})
        return path.read_bytes()

    def event(self, kind, **data):
        self.qmp("input-send-event", {"events": [{"type": kind, "data": data}]})

    def cross(self, other, disconnect=False):
        def move(value):
            self.event("rel", axis="x", value=value)
            time.sleep(.08)

        def key(down, code="f8"):
            self.event("key", key={"type": "qcode", "data": code}, down=down)

        other("center")
        if not disconnect:
            other("probe")
            self("anchor_probe")
        key(True, "shift")
        time.sleep(.2)
        self("edge")
        time.sleep(.25)
        for _ in range(6):
            move(6)
        wait_for(lambda: other()["x"] < 350, 5)
        wait_for(lambda: other()["shift"], 4)
        wait_for(lambda: other()["hover"], 4)
        remote_visibility = self()["shown"], other()["shown"]
        key(True)
        wait_for(lambda: other()["f8"], 4)
        if disconnect:
            self.qmp("set_link", {"name":"nic", "up":False})
            try:
                wait_for(lambda: not other()["f8"] and not other()["shift"] and not other()["peers"], 12)
                key(False)
                key(False, "shift")
                wait_for(lambda: not self()["peers"] and not self()["shift"] and not self()["f8"], 8)
                wait_for(lambda: self()["shown"] and other()["shown"], 5)
                wait_for(lambda: self()["restore_ms"] is not None, 5)
                key(True)
                try:
                    wait_for(lambda: self()["f8"] and not other()["f8"], 4)
                finally:
                    key(False)
            finally:
                self.qmp("set_link", {"name":"nic", "up":True})
            return
        key(False)
        self.event("btn", down=True, button="left")
        wait_for(lambda: other()["button"] and other()["shift"], 5)
        self.event("btn", down=False, button="left")
        key(False, "shift")
        wait_for(lambda: not any(other()[k] for k in ("button", "shift", "f8")), 4)
        # Both Shift keys pressed after crossing. The US guest produces > on the
        # same physical key that produces a comma on a Russian keyboard.
        for expected, modifier in enumerate(("shift", "shift_r"), 1):
            key(True, modifier)
            key(True, "dot")
            try:
                wait_for(lambda: other()["shifted"] == expected, 4)
                require(other()["shift"] and other()["dot"], "Missing client chord")
                require(not self()["shift"] and not self()["dot"], "Chord leaked to host")
            finally:
                key(False, "dot")
                key(False, modifier)
            wait_for(lambda: not other()["shift"] and not other()["dot"], 4)
        for _ in range(12):
            move(-12)
        return_visibility = self()["shown"], other()["shown"]
        key(True)
        try:
            wait_for(lambda: self()["f8"] and not other()["f8"], 4)
        finally:
            key(False)
        return remote_visibility, return_visibility


@contextmanager
def process(cmd, cwd, err=None):
    p = sp.Popen(cmd, cwd=cwd, stdin=sp.PIPE, stdout=sp.PIPE, stderr=err,
                 creationflags=sp.CREATE_NO_WINDOW, env={**os.environ, "TMP":str(cwd),
                 "TEMP":str(cwd), "TMPDIR":str(cwd), "TOKIO_WORKER_THREADS":"2"})
    try:
        yield p
    finally:
        if p.poll() is None:
            p.terminate()
            p.wait(15)
        p.stdin.close()
        p.stdout.close()


@contextmanager
def local(n, root):
    path = root / str(n)
    path.mkdir()
    with process([ROOT / "target/release/examples/pair_local.exe", str(n)], path) as p:
        def send(line):
            p.stdin.write(line)
            p.stdin.flush()
        node = Node(n, send, lines(p.stdout))
        try:
            yield node
        finally:
            if p.poll() is None:
                send(b"exit\n")
                require(p.wait(10) == 0, "Unclean exit")


def ports():
    with ExitStack() as stack:
        sockets = [stack.enter_context(socket.socket(type=socket.SOCK_DGRAM)) for _ in range(2)]
        for s in sockets:
            s.bind(("127.0.0.1", 0))
        return tuple(s.getsockname()[1] for s in sockets)


@contextmanager
def machine(n, pair_ports, install=False, *, capture_failure=True):
    check_space()
    log = LAB / f"qemu{n}.log"
    with ExitStack() as stack:
        server = stack.enter_context(socket.socket())
        server.bind(("127.0.0.1", 0))
        server.listen(1)
        server.settimeout(20)
        cmd = vm_args(n, pair_ports, server.getsockname()[1], install)
        p = stack.enter_context(process(cmd, LAB, stack.enter_context(log.open("wb"))))
        done = threading.Event()

        def watch():
            while not done.wait(2):
                try:
                    check_space()
                except (OSError, ValueError) as error:
                    print(f"Storage guard stopped Windows {n}: {error}", flush=True)
                    p.terminate()
                    return
        watchdog = threading.Thread(target=watch, daemon=True)
        watchdog.start()
        stack.callback(watchdog.join)
        stack.callback(done.set)
        read = lines(p.stdout)
        require("QMP" in json.loads(read()), "Missing QMP greeting")

        def qmp(op, args=None):
            p.stdin.write(json.dumps({"execute":op, "arguments":args or {}}).encode()+b"\r\n")
            p.stdin.flush()
            while True:
                reply = json.loads(read())
                if "error" in reply:
                    raise RuntimeError(reply["error"])
                if "return" in reply:
                    return reply["return"]

        qmp("qmp_capabilities")
        conn = stack.enter_context(server.accept()[0])
        serial = serial_reader(conn)
        try:
            yield p, qmp, conn.sendall, serial
        except Exception:
            if capture_failure and p.poll() is None:
                try:
                    qmp("screendump", {"filename":f"failure{n}.ppm"})
                except Exception:
                    pass
            raise
        finally:
            if p.poll() is None:
                try:
                    qmp("quit")
                    p.wait(8)
                except (RuntimeError, OSError, sp.TimeoutExpired):
                    pass


def install_base(n):
    print(f"Verifying and provisioning Windows {n}", flush=True)
    with staging(n) as path:
        disk(n, path)
        deploy(n)


def deploy(n):
    with machine(n, ports(), True) as (p, qmp, _, read):
        until = time.monotonic()+2400
        while time.monotonic()<until:
            try:
                ready = read(18)
            except TimeoutError:
                qmp("screendump", {"filename":f"install{n}.ppm"})
                continue
            require(ready==b"SWREADY", f"Guest setup failed ({n})")
            require(p.wait(120)==0, "Guest did not shut down")
            return
        raise TimeoutError(f"Windows {n} setup")


def begin_report(report, vm):
    report.parent.mkdir(exist_ok=True)
    data = {"started":datetime.now(timezone.utc).isoformat(),
            "mode":"Windows VMs" if vm else "loopback",
            "version":tomllib.loads((ROOT / "app/Cargo.toml").read_text())["package"]["version"],
            "status":"running","tests":[]}
    report.write_text(json.dumps(data, indent=2), encoding="utf-8")
    return data


def report_path(vm, graphics=False):
    if graphics:
        return ROOT / "artifacts/pair-graphics.json"
    return ROOT / "artifacts" / ("pair-vm.json" if vm else "pair-local.json")


def run(vm, setup=False, graphics=False, displays=False, package_dir=None):
    package_dir = package_dir or ROOT / "dist"
    report = report_path(vm,graphics)
    data = begin_report(report,vm)
    data["graphics_diagnostic"]=graphics
    cases = data["tests"]
    def record(status):
        data["status"]=status
        report.write_text(json.dumps(data,indent=2),encoding="utf-8")
    def step(name):
        if cases:
            cases[-1]["status"]="passed"
        cases.append({"name":name,"status":"running"})
        print(name, flush=True)
        record("running")
    record("running")
    try:
        exe = "pair_lab.exe" if vm else "pair_local.exe"
        data["sha256"] = digest(ROOT / "target/release/examples" / exe)
        if setup:
            data["app_sha256"]=digest(ROOT / "target/release/switchly.exe")
            data["installer_sha256"]=digest(package_dir / "Switchly-win-Setup.exe")
        record("running")
        with ExitStack() as stack:
            if vm:
                for n in (10,11):
                    if not (LAB / f"base{n}.qcow2").exists():
                        install_base(n)
                runtime=graphics_runtime() if graphics else None
                network = ports()
                guests = []
                for n in (10,11):
                    media(n, False, setup, runtime, package_dir)
                    guests.append(stack.enter_context(machine(n,network)))
                a, b = [Node(n, send, read, qmp) for n, (_,qmp,send,read) in zip((10,11),guests)]
            else:
                path = Path(stack.enter_context(tempfile.TemporaryDirectory(dir=report.parent)))
                (path / ".switchly-local").touch()
                a, b = [stack.enter_context(local(n,path)) for n in (10,11)]
            pair(a,b,step,vm)
            if displays:
                step("check temporary Windows display API on unchanged guest mode")
                data["ccd"] = {}
                for node in (a, b):
                    data["ccd"][node.node] = config_probe(node)
                    record("running")
                require(all(value == "verified" for value in data["ccd"].values()),
                        "Guest driver did not verify the temporary mode")
            if setup:
                step("install packaged release and restore window on each guest")
                data["desktop"]={}
                for n,node in ((10,a),(11,b)):
                    data["desktop"][n]=node("desktop")["desktop"]
                    record("running")
                require(all(installed(r,data["app_sha256"],data["installer_sha256"],graphics) for r in data["desktop"].values()),
                        "Installed binary, updater or native smoke failed")
                step("uninstall cancel, retain, reinstall, remove all and reinstall identical build")
                require(all(r.get("lifecycle") is True for r in data["desktop"].values()),
                        "Guest uninstall or reinstall failed")
                step("drag installed window by header and logo but not role button")
                data["drag"]={}
                for n,node in ((10,a),(11,b)):
                    data["drag"][n]=window_drag(node)
                    record("running")
                require(all(all(result.values()) for result in data["drag"].values()),
                        "Window did not follow title bar or moved on a control")
    except BaseException:
        if cases:
            cases[-1]["status"]="failed"
        record("failed")
        raise
    cases[-1]["status"]="passed"
    record("passed")


if __name__=="__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["full","graphics","begin-graphics","setup","begin","prepare","local","vm","displays","install10","install11"])
    parser.add_argument("--package-dir", type=Path)
    args = parser.parse_args()
    mode = args.mode
    if mode == "full":
        run(True, setup=True, graphics=True, displays=True, package_dir=args.package_dir)
        raise SystemExit(0)
    if args.package_dir is not None:
        parser.error("--package-dir requires full")
    if mode.startswith("begin"):
        begin_report(report_path(True,mode=="begin-graphics"),True)
    elif mode=="prepare":
        prepare()
    elif mode.startswith("install"):
        install_base(int(mode[-2:]))
    else:
        run(mode in ("vm","setup","graphics","displays"), mode in ("setup","graphics"), mode=="graphics", mode=="displays")
