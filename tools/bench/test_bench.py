import unittest,tempfile,json
from pathlib import Path
from bench import stats,delta,summarize,profile,parse_pipe,recovery
from analyze_native import analyze
from instrument import transform,REPLACEMENTS
class Tests(unittest.TestCase):
    def test_stats(self):
        self.assertEqual(stats([])['p95'],None);self.assertEqual(stats([1,2,3,4])['p95'],4)
    def test_profile(self):
        with tempfile.TemporaryDirectory() as d:
            a,b=Path(d)/'a',Path(d)/'b';a.write_text('# test\naway_action=sleep\n');profile(a,b,{'away_action':'os_idle','wake_route_port':''});self.assertEqual(b.read_text(),'# test\naway_action=os_idle\nwake_route_port=\n')
            a.write_text('away_action=sleep\naway_action=os_idle\n');self.assertRaises(ValueError,profile,a,b,{'away_action':'os_idle'})
    def test_pipe(self):
        self.assertIsNone(parse_pipe('PS2 1 3 frame present'))
        a=parse_pipe('PS2 1 100 attached'); b=parse_pipe('PS2 1 120 frame present 2 1 '+' '.join(['0']*18));self.assertEqual(recovery([a,b])[0]['attach_to_first_observed_frame_ms'],20)
        self.assertNotIn('energies',b)
    def test_delta(self):
        a=dict(qpc_ns=0,creation_filetime=1,cpu_100ns=0,working_set_bytes=100,private_bytes=200,peak_working_set_bytes=100,peak_private_bytes=200,**{k:0 for k in ('read_ops','write_ops','other_ops','read_bytes','write_bytes','other_bytes','page_faults')});b=dict(a,qpc_ns=1000000000,cpu_100ns=1000000,private_bytes=300)
        self.assertEqual(delta(a,b,4)['cpu_machine_pct'],2.5);self.assertEqual(summarize([a,b],4)['private_bytes_growth'],100)
    def test_native(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/'trace';p.write_text('\n'.join(json.dumps({'line':x}) for x in ('PSBENCH usb_attached 10 11 1000','PSBENCH wake_api 23 24 1000','PSBENCH valid_frame 20 25 1000')));r=analyze(p);self.assertEqual(r['attach_to_first_valid_host_frame_ms']['median'],10);self.assertEqual(r['valid_frame_to_nested_wake_dispatch_ms']['median'],3)
    def test_patch_fails_closed(self):
        self.assertRaises(ValueError,transform,'')
        self.assertTrue(REPLACEMENTS)
if __name__=='__main__':unittest.main()
