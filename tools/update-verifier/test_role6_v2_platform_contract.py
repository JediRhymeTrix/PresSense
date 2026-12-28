import json
from pathlib import Path
from subprocess import CompletedProcess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import role6_v2_hosted as hosted


class PlatformContract(unittest.TestCase):
    def test_dispatch_uses_2026_endpoint_contract_exactly_once(self):
        number = 456
        reply = {"workflow_run_id": number, "run_url":
                 f"https://api.github.com/repos/{hosted.REPO}/actions/runs/{number}",
                 "html_url": f"https://github.com/{hosted.REPO}/actions/runs/{number}"}
        with patch.object(hosted.subprocess, "run", return_value=CompletedProcess([], 0, json.dumps(reply).encode())) as send:
            self.assertEqual(hosted.dispatch({}, 123, 789), number)
            self.assertEqual(send.call_count, 1)
            args, kw = send.call_args
            self.assertIn("X-GitHub-Api-Version: 2026-03-10", args[0])
            self.assertEqual(args[0].count("POST"), 1)
            self.assertEqual(json.loads(kw["input"]), {"ref": "main", "inputs": {"kickoff-id": "789"}})

    def test_dispatch_without_exact_details_has_no_retry(self):
        for raw in (b"", b'{"workflow_run_id":456}', b'{"workflow_run_id":789}'):
            with self.subTest(raw=raw), patch.object(hosted.subprocess, "run",
                    return_value=CompletedProcess([], 0, raw)) as send:
                with self.assertRaises(ValueError):
                    hosted.dispatch({}, 123, 789)
                self.assertEqual(send.call_count, 1)

    def test_pinned_action_bundle_path_staged_without_byte_transformation(self):
        # Mock data follows the pinned action's JSON.stringify(bundle) + EOL
        # contract. It is not a valid or trusted attestation.
        raw = b'{"mediaType":"application/vnd.dev.sigstore.bundle.v0.3+json","verificationMaterial":{},"dsseEnvelope":{}}\n'
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            work = root / "unique-action-subdir"
            work.mkdir()
            original = work / "attestation.json"
            original.write_bytes(raw)
            hosted.stage_attestation_bundle(root, original, 20, lambda: 19)
            self.assertEqual((root / "role6-v2-attestation.jsonl").read_bytes(), raw)
            with self.assertRaises(FileExistsError):
                hosted.stage_attestation_bundle(root, original, 20, lambda: 19)

    def test_staging_rejects_expiry_and_unexpected_shape(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            work = root / "unique-action-subdir"
            work.mkdir()
            original = work / "attestation.json"
            original.write_bytes(b"{}\n")
            with self.assertRaises(ValueError):
                hosted.stage_attestation_bundle(root, original, 20, lambda: 20)
            original.write_bytes(b"{}\n{}\n")
            with self.assertRaises(ValueError):
                hosted.stage_attestation_bundle(root, original, 20, lambda: 19)
            outside = root / "attestation.json"
            outside.write_bytes(b"{}\n")
            with self.assertRaises(ValueError):
                hosted.stage_attestation_bundle(root, outside, 20, lambda: 19)
            self.assertFalse((root / "role6-v2-attestation.jsonl").exists())


if __name__ == "__main__":
    unittest.main()
