import json
import threading
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import initial_alpha_enrollment_kickoff as kickoff
from initial_alpha_enrollment_kickoff import HeldEnrollmentDispatch


class EnrollmentDispatchTest(unittest.TestCase):
    def test_ref_only_exact_reply_and_no_replay(self):
        calls = []

        def post(*args):
            calls.append(args)
            origin = "github.com/JediRhymeTrix/PresSense/actions/runs/37"
            return b"HTTP/2 200\n\n" + json.dumps(dict(
                workflow_run_id=37, run_url="https://api.github.com/repos/"+origin.removeprefix("github.com/"),
                html_url="https://"+origin)).encode()

        dispatch = HeldEnrollmentDispatch(post, lambda *key: True, 11, 19)
        self.assertEqual(dispatch.consume(11, 19, lambda: None), 37)
        self.assertEqual(len(calls), 1)
        self.assertTrue(calls[0][0].endswith("/actions/workflows/19/dispatches"))
        self.assertEqual(calls[0][1:], ("2026-03-10", b'{"ref":"main"}'))
        with self.assertRaises(ValueError):
            dispatch.consume(11, 19, lambda: None)
        self.assertEqual(len(calls), 1)

    def test_unsigned_scope_and_ambiguous_post_fail(self):
        calls = []

        def post(*args):
            calls.append(args)
            return b"HTTP/2 204\n\n"

        dispatch = HeldEnrollmentDispatch(post, lambda *key: True, 11, 19)
        with self.assertRaises(ValueError):
            dispatch.consume(12, 19, lambda: None)
        self.assertFalse(calls)
        with self.assertRaises(ValueError):
            dispatch.consume(11, 19, lambda: None)
        with self.assertRaises(ValueError):
            dispatch.consume(11, 19, lambda: None)
        self.assertEqual(len(calls), 1)


    def test_concurrent_and_reconstructed_one_shot(self):
        started, finish = threading.Event(), threading.Event()
        keys, posts, failures = [], [], []
        lock = threading.Lock()

        def reserve(*key):
            with lock:
                if key in keys:
                    return False
                keys.append(key)
                return True

        def post(*args):
            posts.append(args)
            started.set()
            finish.wait(3)
            return b"HTTP/2 204\n\n"

        dispatch = HeldEnrollmentDispatch(post, reserve, 11, 19)
        def first():
            try:
                dispatch.consume(11, 19, lambda: None)
            except ValueError:
                failures.append("refused")
        thread = threading.Thread(target=first)
        thread.start()
        try:
            self.assertTrue(started.wait(3))
            with self.assertRaises(ValueError):
                dispatch.consume(11, 19, lambda: None)
            with self.assertRaises(ValueError):
                HeldEnrollmentDispatch(post, reserve, 11, 29).consume(11, 29, lambda: None)
        finally:
            finish.set()
            thread.join(4)
        self.assertEqual((len(keys), len(posts), failures), (1, 1, ["refused"]))

    def test_missing_reservation_or_failed_freshness_never_posts(self):
        def never(*args):
            self.fail("unexpected POST")
        with self.assertRaises(ValueError):
            HeldEnrollmentDispatch(never, None, 11, 19).consume(11, 19, lambda: None)
        def changed():
            raise ValueError("original kickoff or protected main changed")
        dispatch = HeldEnrollmentDispatch(never, lambda *key: True, 11, 19)
        with self.assertRaises(ValueError):
            dispatch.consume(11, 19, changed)
        with self.assertRaises(ValueError):
            dispatch.consume(11, 19, lambda: None)

    def test_slow_final_workflow_read_cannot_spend_into_a_late_post(self):
        # The GitHub fixture advances time during the final workflow metadata
        # read, not a later POST response or mutable source comparison.
        plan=SimpleNamespace(kickoff_run=11,kickoff_workflow=12,enrollment_workflow=19,
                             enrollment_commit="a"*40)
        active={"id":11,"status":"in_progress","conclusion":None}
        w={"id":12,"path":kickoff.KICKOFF,"state":"active"}
        now=[10]
        seen=[]
        class Read:
            def json(self,path):
                if path.endswith("/actions/workflows/12"):
                    now[0]=20
                    return w
                if path.endswith("/actions/runs/11/attempts/1"):
                    return active
                if path.endswith("/branches/main"):
                    return {"name":"main","protected":True,"commit":{"sha":plan.enrollment_commit}}
                raise AssertionError("unexpected fixture route")
        dispatch=HeldEnrollmentDispatch(lambda *args:self.fail("POST after original cutoff"),
                                         lambda *key:(seen.append(key) or True),11,19)
        with patch.object(kickoff,"preverify_kickoff",return_value=(10,20,{},w,{})), \
             patch.object(kickoff,"observed_run",return_value=True), \
             patch.object(kickoff,"normalize_stock_enrollment_path",side_effect=lambda row,*args:row):
            with self.assertRaises(ValueError):
                kickoff.run_verified_kickoff(Read(),lambda:now[0],plan,1,b"",b"",dispatch)
        self.assertEqual(len(seen),1)
