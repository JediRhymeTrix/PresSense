import unittest

from score_holdout import load_labels, score


class ContinuousHoldoutTest(unittest.TestCase):
    def test_false_transitions_latency_blip_and_stale(self):
        labels = load_labels(b"0 sit\n500 lean\n1000 away\n2200 blip\n3000 return\n")
        transitions = [
            (40, "present", "motion"),
            (600, "pending", "no-evidence"),
            (760, "away", "absence"),
            (840, "present", "motion"),
            (1100, "pending", "no-evidence"),
            (2100, "away", "absence"),
            (2300, "present", "motion"),
            (2800, "unknown", "stale"),
            (3170, "present", "motion"),
            (3450, "unknown", "disconnected"),
            (3500, "unknown", "finished"),
        ]
        result = score(labels, transitions, 3500)
        self.assertFalse(result["approved"])
        self.assertEqual(result["false_sleep_candidates"], 1)
        self.assertEqual(result["false_wake_candidates"], 1)
        self.assertEqual([phase["confirmation_ms"] for phase in result["phases"]],
                         [40, 340, 1100, None, 170])
        self.assertEqual(result["unknown_transitions"], [
            {"ms": 2800, "reason": "stale"}, {"ms": 3450, "reason": "disconnected"}
        ])
        quiet_blip = score(labels, [item for item in transitions if item[0] != 2300], 3500)
        self.assertEqual(quiet_blip["false_wake_candidates"], 0)

    def test_present_carried_across_away_and_blip_is_unresolved(self):
        labels = load_labels(b"0 sit\n1000 lean\n3000 away\n6000 blip\n7500 return\n")
        result = score(labels, [(100, "present", "motion")], 9000)
        self.assertFalse(result["approved"])
        self.assertEqual(result["false_wake_candidates"], 0)
        away, blip = result["phases"][2:4]
        self.assertFalse(away["resolved"])
        self.assertIsNone(away["confirmation_ms"])
        self.assertEqual(away["state_ms"]["present"], 3000)
        self.assertEqual(blip["state_ms"]["present"], 1500)
        self.assertEqual(result["duration_ms"], {
            "total_ms": 9000, "expected_ms": 4400, "unexpected_ms": 4500,
            "pending_ms": 0, "unavailable_ms": 100,
        })

    def test_reconnect_in_blip_keeps_unavailable_and_unexpected_separate(self):
        labels = load_labels(b"0 sit\n1000 lean\n3000 away\n6000 blip\n7500 return\n")
        result = score(labels, [
            (100, "present", "motion"), (3600, "pending", "no-evidence"),
            (4500, "away", "absence"), (6200, "unknown", "disconnected"),
            (6300, "present", "motion"), (6900, "away", "absence"),
            (8000, "present", "motion"),
        ], 9000)
        blip = result["phases"][3]
        self.assertEqual(blip["state_ms"], {"unknown": 100, "pending": 0, "present": 600, "away": 800})
        self.assertEqual(blip["unexpected_ms"], 600)
        self.assertEqual(blip["unavailable_ms"], 100)
        self.assertEqual(result["false_wake_candidates"], 0)
        self.assertEqual(sum(v for k, v in result["duration_ms"].items() if k != "total_ms"), 9000)

    def test_boundary_events_have_no_duration_in_prior_phase_or_at_end(self):
        labels = load_labels(b"0 sit\n1 lean\n2 away\n3 blip\n4 return\n")
        result = score(labels, [(2, "away", "absence"), (5, "present", "motion")], 5)
        self.assertFalse(result["phases"][1]["resolved"])
        self.assertEqual(result["phases"][2]["confirmation_ms"], 0)
        self.assertEqual(result["phases"][4]["unexpected_ms"], 1)
        self.assertIsNone(result["phases"][4]["confirmation_ms"])

    def test_missing_reordered_labels_and_premature_eof(self):
        for labels in [b"10 sit\n", b"0 sit\n", b"0 sit\n10 lean\n10 away\n20 blip\n30 return\n"]:
            with self.assertRaises(ValueError):
                load_labels(labels)
        with self.assertRaises(ValueError):
            score(load_labels(b"0 sit\n10 lean\n20 away\n30 blip\n40 return\n"), [], 39)


if __name__ == "__main__":
    unittest.main()
