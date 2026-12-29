import unittest
from alpha_solo_commission import ApprovedProductionPolicy
from initial_alpha_commission_entry import HeldCommissioningRun, run_held

class UntypedOrWrongRun(unittest.TestCase):
    def test_no_default_role_or_wrong_run_can_read(self):
        held = HeldCommissioningRun(ApprovedProductionPolicy("a"*40, 1, 2, 3), 8, 9, 10, "b"*64, 5, "c"*40, "d"*64)
        class NoRead:
            def json(self, path):
                raise AssertionError("unauthorized call read GitHub")
        for supplied, run in [(None, 9),(held, 8),(held, "9")]:
            with self.assertRaises(ValueError):
                run_held(NoRead(), lambda: 1, supplied, b"{}", run)

if __name__ == "__main__":
    unittest.main()