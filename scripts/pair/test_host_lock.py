import unittest
from unittest.mock import Mock, patch

from host_lock import activity, confirm_lock, guests


class HostLockTests(unittest.TestCase):
    @patch("host_lock.activity", return_value=False)
    @patch("host_lock.idle_control")
    def test_client_saver_requires_fresh_idle_baseline(self, control, motion):
        from host_lock import idle_client
        for stale in (None, -1, 30, True):
            client = Mock(return_value={"locked": False, "idle_seconds": stale})
            with self.assertRaises(AssertionError):
                idle_client(client)
            client.assert_called_once_with("session")
        control.assert_not_called()
        client = Mock(side_effect=[{"locked": False, "idle_seconds": 0}, {"timer":[1,1,15]}])
        idle_client(client)
        motion.assert_called_with(client, client, 2)
        control.assert_called_once_with(client)

    def test_client_pause_requires_trust_selection_and_policy_convergence(self):
        from host_lock import client_paused
        a = dict(selected=True, managed=False, running=True, trusted=1, code=None,
                 peers=1, send=False, receive=False, generation=2)
        b = dict(a, locked=True, pinned=True, mirror=2)
        self.assertTrue(client_paused(a, b))
        for change in (dict(selected=False), dict(managed=True), dict(generation=0)):
            self.assertFalse(client_paused(a | change, b))
        for change in (dict(pinned=False), dict(code="pending"), dict(trusted=0),
                       dict(locked=False), dict(mirror=3), dict(receive=True)):
            self.assertFalse(client_paused(a, b | change))

    def test_lock_alone_is_insufficient_for_pause(self):
        from host_lock import assert_paused

        a = dict(locked=True, managed=False, running=True, peers=1, send=False,
                 receive=False, generation=2)
        b = dict(peers=1, send=False, receive=False, mirror=2, shift=False, button=False)
        def once(predicate, timeout):
            self.assertTrue(predicate())
        with patch("host_lock.wait_for", once):
            assert_paused(Mock(return_value=a), Mock(return_value=b), 1)
            for change in (dict(managed=True), dict(send=True), dict(peers=0), dict(generation=1)):
                with self.assertRaises(AssertionError):
                    assert_paused(Mock(return_value=a | change), Mock(return_value=b), 1)
            for change in (dict(button=True), dict(shift=True), dict(receive=True)):
                with self.assertRaises(AssertionError):
                    assert_paused(Mock(return_value=a), Mock(return_value=b | change), 1)

    def test_only_dismiss_a_running_secure_saver_once_then_verify_lock(self):
        from host_lock import idle_control

        saver = {"locked": False, "timer": [1, 1, 15], "idle_seconds": 32, "saver_running": 1}
        host = Mock(side_effect=[saver, {"locked": True}])
        idle_control(host)
        host.event.assert_called_once()
        self.assertEqual(host.call_count, 2)

    def test_dont_dismiss_after_lock_or_in_unknown_state(self):
        from host_lock import idle_control

        host = Mock(return_value={"locked": True})
        idle_control(host)
        host.event.assert_not_called()
        host.return_value = {"locked": None}
        with self.assertRaises(AssertionError):
            idle_control(host)
        host.event.assert_not_called()

    def test_running_saver_without_lock_is_inconclusive(self):
        from host_lock import idle_control

        host = Mock(return_value={"locked": False, "timer": [1, 1, 15],
                                  "idle_seconds": 32, "saver_running": 1})
        with patch("host_lock.confirm_lock", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            idle_control(host)
        host.event.assert_called_once()

    @patch("builtins.print")
    @patch("host_lock.guests")
    @patch("host_lock.observe")
    def test_idle_control_timeout_does_not_hide_other_cases(self, observe, guests, _print):
        from host_lock import run_cases
        guests.return_value.__enter__.return_value = (Mock(), Mock())
        observe.side_effect = [TimeoutError(), None, None, None]
        results = []
        with self.assertRaises(AssertionError):
            run_cases(results.append)
        self.assertEqual([r["status"] for r in results], ["failed", "passed", "passed", "passed"])
        self.assertEqual([c.args[2:] for c in observe.call_args_list],
                         [(True, True), (False, True), (True, False), (False, False)])
        self.assertEqual(guests.return_value.__exit__.call_count, 4)

    def test_failed_or_unknown_status_is_never_a_lock(self):
        for state in ({}, {"locked": None}, {"locked": 0}):
            with self.assertRaises(AssertionError):
                confirm_lock(Mock(return_value=state))

    def test_manual_request_alone_is_insufficient(self):
        host = Mock(side_effect=[{"locked": False}, {"locked": True}])
        confirm_lock(host)
        self.assertEqual(host.call_count, 2)

    def test_idle_control_must_be_faster_than_active_interval(self):
        from host_lock import ACTIVE_SECONDS, SAVER_SECONDS

        with patch("host_lock.wait_for", side_effect=TimeoutError) as wait:
            with self.assertRaises(TimeoutError):
                confirm_lock(Mock())
            self.assertLess(SAVER_SECONDS + wait.call_args.args[1], ACTIVE_SECONDS)

    def test_timer_must_be_enabled_secure_and_shorter_than_control(self):
        from host_lock import verify_timer

        for settings in (None, [1, 0, 15], [0, 1, 15], [1, 1, 0], [1, 1, 300]):
            with self.assertRaises(AssertionError):
                verify_timer({"timer": settings})
        verify_timer({"timer": [1, 1, 15]})

    def test_lock_replaces_coordinates_during_local_motion(self):
        host = Mock(side_effect=[{"locked": False, "y": 100},
                                 {"locked": False, "y": 100},
                                 {"locked": True}])
        self.assertTrue(activity(host, host, 5))
        host.event.assert_called_once()

    def test_no_input_if_target_position_unavailable(self):
        host = Mock(return_value={"locked": False})
        with self.assertRaises(AssertionError):
            activity(host, host, 5)
        host.event.assert_not_called()

    def test_no_input_after_observed_lock(self):
        host = Mock(return_value={"locked": True})
        self.assertTrue(activity(host, Mock(), 5))
        host.event.assert_not_called()

    def test_no_activity_claim_if_target_pointer_never_moves(self):
        host = Mock(return_value={"locked": False})
        with self.assertRaises(AssertionError), patch("host_lock.wait_for", side_effect=TimeoutError):
            activity(host, Mock(return_value={"locked": False, "y": 200}), 5)

    @patch("host_lock.media")
    @patch("host_lock.machine")
    def test_both_vms_suppress_failure_screenshots(self, machine, media):
        machine.return_value.__enter__.return_value = (None, Mock(), Mock(), Mock())
        with patch("host_lock.Node"), guests():
            pass
        self.assertEqual([call.args[0] for call in machine.call_args_list], [10, 11])
        self.assertTrue(all(c.kwargs["capture_failure"] is False for c in machine.call_args_list))
