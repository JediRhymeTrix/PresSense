import unittest

from perf_tree import descendants, overview, summarize


class ProcessTreeTest(unittest.TestCase):
    def test_descendants_exclude_unrelated_processes(self):
        self.assertEqual(descendants({1: 0, 2: 1, 3: 2, 4: 0, 5: 4}, {1}), {1, 2, 3})

    def test_tree_recovery_group_cpu_and_missing_memory(self):
        def sample(pid, created, time, cpu, private_ws):
            return {"pid": pid, "creation_filetime": created, "qpc_ns": time,
                    "cpu_100ns": cpu, "private_working_set_bytes": private_ws,
                    "private_bytes": 200, "working_set_bytes": 300}

        second = 1_000_000_000
        rows = [
            [sample(1, 10, 0, 0, 100)],
            [sample(1, 10, second, 40_000, 100), sample(2, 20, second, 0, 50)],
            [sample(1, 10, 2 * second, 80_000, 100), sample(2, 20, 2 * second, 120_000, 100)],
            [sample(1, 10, 3 * second, 120_000, 100), sample(2, 21, 3 * second, 0, None)],
            [sample(1, 10, 4 * second, 160_000, 100)],
        ]
        frames = [{"at_ns": i * second, "sampling_ns": 1_000, "missing_pids": [], "samples": samples}
                  for i, samples in enumerate(rows)]
        frames[4]["missing_pids"] = [3]
        scored = summarize(frames, 8)
        self.assertAlmostEqual(scored[1]["cpu_machine_pct_sampled_lower_bound"], 0.05)
        self.assertAlmostEqual(scored[2]["cpu_machine_pct_sampled_lower_bound"], 0.2)
        self.assertEqual(scored[2]["sampled_memory_sum"]["private_working_set_bytes"], 200)
        self.assertEqual(scored[2]["sampled_memory_sum"]["private_bytes"], 400)
        self.assertIsNone(scored[3]["sampled_memory_sum"]["private_working_set_bytes"])
        self.assertTrue(scored[3]["tree_changed"])
        self.assertIsNone(scored[3]["processes"][1]["cpu_machine_pct"])
        self.assertIsNone(scored[4]["sampled_memory_sum"]["private_bytes"])
        totals = overview(scored)
        self.assertEqual(totals["samples_with_read_errors"], 1)
        self.assertEqual(totals["tree_change_intervals"], 3)
        self.assertAlmostEqual(totals["cpu_machine_pct_time_weighted_sampled_lower_bound"], 0.0875)
        self.assertEqual(totals["sampled_memory_peaks"]["private_working_set_bytes"], 200)


if __name__ == "__main__":
    unittest.main()
