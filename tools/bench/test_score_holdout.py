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

    def test_missing_reordered_labels_and_premature_eof(self):
        for labels in [b"10 sit\n", b"0 sit\n", b"0 sit\n10 lean\n10 away\n20 blip\n30 return\n"]:
            with self.assertRaises(ValueError):
                load_labels(labels)
        with self.assertRaises(ValueError):
            score(load_labels(b"0 sit\n10 lean\n20 away\n30 blip\n40 return\n"), [], 39)


if __name__ == "__main__":
    unittest.main()
