import sys
import unittest
from pathlib import Path

from produce_initial_stock_release_seed import current_original, produce


class StockSeedRefusals(unittest.TestCase):
    def test_other_job_refuses_before_any_github_read(self):
        with self.assertRaises(ValueError):
            current_original(None,{"GITHUB_JOB":"ordinary-ci"},123,"a"*40)

    def test_missing_approved_inputs_refuses_before_any_read(self):
        with self.assertRaises(ValueError):
            produce(None,{},Path.cwd()/"absent",Path.cwd()/"must-not-create")


if __name__=="__main__":
    unittest.main()
