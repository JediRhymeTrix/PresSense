"""Neutral fixture for exact-byte startup and bounded Windows Job cleanup."""
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest


@unittest.skipUnless(os.name == "nt", "Windows kernel process containment")
class Role4WorkerContainment(unittest.TestCase):
    def test_bounds_round_trip_and_timeout(self):
        import _winapi
        import msvcrt
        from stock_role4_win_child import own_role4_cancel, start_role_worker

        own = _winapi.GetCurrentProcess()
        for timeout in (False, True):
            with self.subTest(timeout=timeout), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                script = root / "neutral.py"
                script.write_text(
                    'import ctypes, sys, time\n'
                    'assert sys.argv[1:] == ["--role4-worker"]\n'
                    'sys.stdout.buffer.write(b"OK")\n'
                    'sys.stdout.buffer.flush()\n'
                    'request = sys.stdin.buffer.read(1)\n'
                    'if request == b"T": time.sleep(30)\n'
                    'elif request != b"G": sys.exit(2)\n',
                    encoding="ascii",
                )
                reader, parent_writer = os.pipe()
                parent_reader, writer = os.pipe()
                child_dup = None
                try:
                    def run():
                        nonlocal child_dup
                        supervisor = _winapi.DuplicateHandle(own, own, own, 0x101000, False, 0)
                        try:
                            with own_role4_cancel() as (master, query), start_role_worker(
                                    sys.executable, script, cwd=root,
                                    stdin_read=msvcrt.get_osfhandle(reader),
                                    stdout_write=msvcrt.get_osfhandle(writer), supervisor=supervisor, cancel=master,
                                    deadline_ns=time.monotonic_ns() + (2 if timeout else 5) * 10**9,
                            ) as worker:
                                self.assertGreater(worker.pid, 0)
                                self.assertEqual(len(set(worker.job_aliases + worker.cancel_aliases)), 4)
                                child_dup = _winapi.DuplicateHandle(own, worker.process, own, 0x100000, False, 0)
                                os.write(parent_writer, b"T" if timeout else b"G")
                                return worker.finish()
                        finally:
                            _winapi.CloseHandle(supervisor)

                    if timeout:
                        with self.assertRaises(TimeoutError):
                            run()
                        self.assertEqual(_winapi.WaitForSingleObject(child_dup, 1500), 0)
                    else:
                        self.assertEqual(run(), 0)
                        self.assertEqual(os.read(parent_reader, 2), b"OK")
                finally:
                    for handle in (reader, parent_writer, parent_reader, writer):
                        os.close(handle)
                    if child_dup:
                        _winapi.CloseHandle(child_dup)


if __name__ == "__main__":
    unittest.main()
