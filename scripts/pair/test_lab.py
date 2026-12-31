import itertools
import unittest
from unittest.mock import patch
import tempfile
from pathlib import Path
from xml.etree import ElementTree as ET

from lab import vm_args, answer, check_image, network, budget
from scenarios import permissions, wait_for, verify_codes


class LossTiming(unittest.TestCase):
    def test_missing_late_or_unordered_is_not_a_pass(self):
        from scenarios import verify_loss_timing
        verify_loss_timing(dict(input_ms=0, restore_ms=500))
        for route, restore in [(None, 300), (0, None), (1, 501), (350, 300), (300, 300), (False, 300)]:
            with self.assertRaises(AssertionError):
                verify_loss_timing(dict(input_ms=route, restore_ms=restore))


class LabTests(unittest.TestCase):
    def test_full_gate_checks_modes_before_installing_the_candidate(self):
        import run
        import json
        from types import SimpleNamespace
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            report = path / "result.json"
            with patch.object(run, "report_path", return_value=report), \
                 patch.object(run, "digest", side_effect=lambda file: file.name), \
                 patch.object(run, "LAB", path), patch.object(run, "install_base"), \
                 patch.object(run, "graphics_runtime"), patch.object(run, "ports"), \
                 patch.object(run, "media") as media, patch.object(run, "machine") as vm, \
                 patch.object(run, "Node", side_effect=lambda n, *_: SimpleNamespace(node=n)), patch.object(run, "pair"), \
                 patch.object(run, "config_probe", return_value="mismatch"):
                vm.return_value.__enter__.return_value = (None,) * 4
                with self.assertRaisesRegex(AssertionError, "Guest driver"):
                    run.run(True, setup=True, graphics=True, displays=True, package_dir=path)
                self.assertEqual(media.call_args.args[-1], path)
                self.assertEqual(json.loads(report.read_text())["status"], "failed")

    def test_slow_boot_budget_is_only_for_vm_greeting(self):
        from run import Node
        for qmp, expected in [(None,30),(object(),1800)]:
            deadlines = []
            def read(timeout=12):
                deadlines.append(timeout)
                return b"SWNODE 10" if len(deadlines)==1 else b"{}"
            node=Node(10,lambda data:None,read,qmp)
            node()
            self.assertEqual(deadlines,[expected,12])

    def test_ccd_result_is_separate_from_input_and_never_a_path(self):
        from scenarios import config_probe
        self.assertEqual(config_probe(lambda cmd: {"ccd":"verified"}),"verified")
        for status in ("inventory","validate","apply","mismatch"):
            self.assertEqual(config_probe(lambda cmd: {"ccd":status}),status)
        for value in (None, "unverified", "unexpected text"):
            with self.assertRaises(AssertionError):
                config_probe(lambda cmd: {"ccd":value})

    def test_picker_spans_activation_and_reopens_without_paths(self):
        from scenarios import picker_baseline
        calls = []
        def guest(command="state"):
            calls.append(command)
            result = {"pick_ok": "accepted", "pick_cancel": "cancelled"}.get(command, "primary")
            return {"picker": result, "managed": "layout" in calls}
        picker_baseline(guest)
        self.assertEqual([c for c in calls if c != "state"],
                         ["pick", "layout", "pick_cancel", "pick", "pick_ok"])
        for bad in ("missing", "offscreen", "cancelled", None):
            with self.subTest(bad=bad), self.assertRaises(AssertionError):
                picker_baseline(lambda command="state": {"picker": bad, "managed": False})
        for lost in (3, 4, 5):
            calls.clear()
            def drop(command="state"):
                state = guest(command)
                if len(calls) == lost:
                    state["managed"] = False
                return state
            with self.subTest(lost=lost), self.assertRaises(AssertionError):
                picker_baseline(drop)

    def test_only_private_point_to_point_ethernet(self):
        a, b = [network(n, (20001, 20002)) for n in (10, 11)]
        self.assertIn("udp=127.0.0.1:20002,localaddr=127.0.0.1:20001", a)
        self.assertIn("udp=127.0.0.1:20001,localaddr=127.0.0.1:20002", b)
        with self.assertRaises(ValueError):
            network(9, (1, 2))

    def test_disposable_disks_without_host_devices(self):
        args = vm_args(10, (20001, 20002), 30500, False)
        self.assertIn("-snapshot", args)
        line = " ".join(args)
        for item in ["hostfwd", "user,", "tap,", "physicaldrive", "0.0.0.0", "virtfs", "smb="]:
            self.assertNotIn(item, line.lower())
        self.assertIn("-display none", line)
        self.assertIn("-qmp stdio", line)
        self.assertNotIn("-snapshot", vm_args(11, (1, 2), 30500, True))

    def test_attended_values_and_per_guest_identity(self):
        for n in (10, 11):
            xml = ET.fromstring(answer(n, "OnlyForTheGuest!"))
            self.assertEqual(xml.findtext(".//{*}ComputerName"), f"SWPAIR{n}")
            self.assertIn("OnlyForTheGuest!", list(xml.itertext()))
            self.assertEqual(xml.findtext(".//{*}AcceptEula"), "true")
        with self.assertRaises(ValueError):
            answer(7, "Invalid")

    def test_guest_runs_without_admin_rights_and_deployment_is_guarded(self):
        root = Path(__file__).parent
        boot = (root / "boot.cmd").read_text()
        self.assertIn("%LOCALAPPDATA%", boot)
        self.assertNotIn(r"copy /y %%d:\probe.exe C:\probe.exe", boot)
        deploy = (root / "deploy.cmd").read_text()
        self.assertIn("SWPAIR-LAB", deploy)
        self.assertNotIn("echo clean", deploy.lower())
        self.assertIn("type=1,manufacturer=SWPAIR-LAB", vm_args(11,(1,2),5001,True))

    def test_publish_disk_only_after_clean_exit(self):
        from lab import staging
        with tempfile.TemporaryDirectory() as d, patch("lab.LAB", Path(d)):
            with self.assertRaises(TimeoutError):
                with staging(10) as temp:
                    temp.write_bytes(b"partial")
                    raise TimeoutError()
            self.assertFalse(temp.exists())
            with staging(10) as tmp:
                tmp.write_bytes(b"ready")
            with self.assertRaises(FileExistsError):
                with staging(10):
                    self.fail("must keep existing disk")
            self.assertEqual((Path(d) / "base10.qcow2").read_bytes(), b"ready")

    def test_snapshot_budget_includes_other_vm_and_free_space(self):
        from lab import capacity
        with self.assertRaises(ValueError):
            capacity(98_000_000_000, 90_000_000_000)
        with self.assertRaises(OSError):
            capacity(40_000_000_000, 1_000_000_000)
        capacity(46_000_000_000, 70_000_000_000)

    def test_report_marks_new_run_before_any_guest_starts(self):
        from run import begin_report
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "report.json"
            p.write_text('{"status":"passed"}')
            data = begin_report(p,True)
            self.assertIn("started",data)
            self.assertIn("version",data)
            self.assertNotIn("passed",p.read_text())

    def test_no_install_from_corrupt_media(self):
        with self.assertRaises(ValueError):
            check_image(Path(__file__), 10)
        with self.assertRaises(ValueError):
            budget(97 * 1024**3, 10 * 1024**3)

    def test_each_direction_requires_both_permissions(self):
        for a, b in itertools.product(range(4), repeat=2):
            self.assertEqual(permissions(a, b), (
                (a, b) in {(0, 0), (0, 2), (1, 0), (1, 2)},
                (a, b) in {(0, 0), (0, 1), (2, 0), (2, 1)}))

    def test_no_accept_on_mismatch_or_empty_requests(self):
        for codes in [("", ""), ("a", "b"), (None, None)]:
            with self.assertRaises(AssertionError):
                verify_codes(*codes)

    def test_install_requires_exact_release_and_native_window(self):
        from scenarios import installed
        good = {"clean":True,"setup":"package","hash":"abc", "restored":True, "installed":True}
        self.assertTrue(installed(good,"abc","package"))
        self.assertFalse(installed(good,"def","package"))
        self.assertFalse(installed(good,"abc","wrong"))
        self.assertFalse(installed({k:v for k,v in good.items() if k!="clean"},"abc","package"))
        for field in ["installed","restored"]:
            self.assertFalse(installed({**good,field:False},"abc","package"))

    def test_graphics_diagnostics_never_override_clean_result(self):
        from scenarios import installed
        from run import report_path
        self.assertNotEqual(report_path(True),report_path(True,True))
        result={"setup":"ok","hash":"one","restored":True,"installed":True,
                "clean":False,"mesa":True}
        self.assertFalse(installed(result,"one","ok"))
        self.assertTrue(installed(result,"one","ok",True))
        result["restored"]=False
        self.assertFalse(installed(result,"one","ok",True))

    def test_same_content_after_rewrite_fails(self):
        from scenarios import unchanged
        original = {"content":45, "sequence":10}
        self.assertTrue(unchanged(original,original))
        self.assertFalse(unchanged(original,{**original,"sequence":12}))
        self.assertFalse(unchanged(original,{**original,"content":46}))

    def test_first_run_dismissal_uses_only_escape(self):
        from scenarios import dismiss_guest_prompt
        from unittest.mock import Mock
        node=Mock()
        with patch("scenarios.time.sleep"):
            dismiss_guest_prompt(node)
        self.assertEqual(len(node.event.call_args_list),2)
        for call,down in zip(node.event.call_args_list,(True,False)):
            self.assertEqual(call.args,("key",))
            self.assertEqual(call.kwargs,{"key":{"type":"qcode","data":"esc"},"down":down})

    def test_drag_failure_still_releases_button(self):
        from run import Node
        from scenarios import window_drag
        from unittest.mock import Mock
        node = Mock(spec=Node,return_value={"window":[0,0],"x":12,"y":12})
        with patch("scenarios.time.sleep"), patch("scenarios.wait_for",side_effect=[None,None,TimeoutError()]):
            with self.assertRaises(TimeoutError):
                window_drag(node)
        node.event.assert_called_with("btn",down=False,button="left")

    def test_serial_boundaries_timeout_and_disconnect(self):
        from run import serial_reader
        import socket
        a,b=socket.socketpair()
        with a,b:
            read=serial_reader(a)
            b.sendall(b"first\r\nsecond\npart")
            self.assertEqual(read(.5),b"first")
            self.assertEqual(read(.5),b"second")
            with self.assertRaises(TimeoutError):
                read(.1)
            b.sendall(b"ial\n")
            self.assertEqual(read(.5),b"partial")
            b.close()
            with self.assertRaises(RuntimeError):
                read(.5)

    def test_drag_requires_rendered_caption_and_not_just_an_hwnd(self):
        from scenarios import has_logo
        header = b"P6\n120 90\n255\n"
        image = bytearray([17,17,19]*120*90)
        self.assertFalse(has_logo(header+image,[12,16]))
        for y in range(42,68):
            k = (y*120+38)*3
            image[k:k+36]=bytes([48,69,76])*12
        self.assertTrue(has_logo(header+image,[12,16]))
        self.assertFalse(has_logo(header+image,[54,16]))

    def test_window_must_follow_pointer_except_on_controls(self):
        from scenarios import moved
        origin = [12,16]
        self.assertTrue(moved(origin,[52,29],[142,33],[182,46],True))
        self.assertFalse(moved(origin,[12,16],[142,33],[182,46],True))
        self.assertFalse(moved(origin,[52,29],[142,33],[182,46],False))
        self.assertTrue(moved(origin,[12,16],[142,33],[182,46],False))
        self.assertFalse(moved(origin,origin,[142,33],[142,33],False))

    def test_timeout_fails_instead_of_skipping(self):
        with self.assertRaises(TimeoutError):
            wait_for(lambda: False, 0)
