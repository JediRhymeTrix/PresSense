"""Offline only. Run python3 tests/radar_continuity.py <pressense> [baseline-pressense]."""
from pathlib import Path
from statistics import median
from subprocess import run
from sys import argv
from tempfile import TemporaryDirectory
from time import perf_counter

positive = 'f4f3f2f1230001aa038c003f98002d9600080802043f0a071404070100012d0e050707080603015500f8f7f6f5'
empty = positive[:38] + '00' * 18 + positive[74:]
basic = 'f4f3f2f10d0002aa' + '00' * 9 + '5500f8f7f6f5'
assert len(bytes.fromhex(basic)) == 23
config = 'absence_ms=1000\nreturn_ms=80\nstale_ms=900\nwake_route_port=replay\naway_action=sleep\n'


def exercise(root):
    agent = Path(argv[1]).resolve()
    source, profile = root / 'fixture.replay', root / 'test.conf'

    def replay(rows, option='--trace-power', policy=config):
        profile.write_text(policy)
        source.write_text(''.join(f'{t} {value}\n' for t, value in rows))
        return run([agent, 'replay', source, profile, option], check=True, timeout=10,
                   capture_output=True, text=True).stdout.splitlines()

    def effects(lines):
        return [line for line in lines if 'simulated-' in line or ' shade=' in line]

    # Fresh engineering every 100 ms, five valid Basic reports, recovery at +600.
    # Basic is normally filtered by firmware. Inject it here to test the host too.
    short = [(0, positive)] + [(100*i, basic) for i in range(1, 6)] + [(600, positive)]
    assert not effects(replay(short))
    frames = [line.split()[2] for line in replay(short, '--telemetry') if ' frame ' in line]
    assert frames == ['0', '600'], frames
    for filler in [basic, 'tick', '00ff0102', basic[:-2] + 'ff']:
        outage = [(0, positive)] + [(100*i, filler) for i in range(1, 51)] + [(5100, positive)]
        result = replay(outage)
        assert not effects(result) and '900 state=unknown reason=stale' in result
        assert '5100 state=present reason=motion' in result
        assert not effects(replay(outage, '--trace-actions', config + 'auto_lock_ms=300\n'))
        assert not effects(replay(outage, '--trace-power', config.replace('=sleep', '=software_shade')))
    split = [(0, positive), (100, positive[:44]), (1000, positive[44:]), (1100, positive)]
    assert [s for s in replay(split) if 'state=present' in s] == [
        '0 state=present reason=motion', '1100 state=present reason=motion']
    away = [(0, positive), (100, empty), (500, empty), (900, empty), (1100, empty)]
    result = replay(away + [(1500, basic), (2000, 'tick'), (2050, empty),
                            (2200, positive), (2279, positive), (2280, positive), (2400, 'disconnect')])
    assert effects(result) == ['1100 simulated-display-sleep', '2280 simulated-display-wake'], result
    # An already re-established Away verdict must not incur two return delays.
    sustained = replay(away + [(2000, 'tick'), (2100, empty), (2600, empty), (3100, empty),
                               (3200, positive), (3279, positive), (3280, positive)])
    assert effects(sustained) == ['1100 simulated-display-sleep', '3280 simulated-display-wake'], sustained
    print('Short Basic interruption, silence/noise, stale prefix, hold and debounced wake passed')
    if len(argv) == 3:
        baseline = Path(argv[2]).resolve()
        profile.write_text(config)
        source.write_text(''.join(f'{i*100} {positive}\n' for i in range(50000)))
        durations = {agent: [], baseline: []}
        reference = None
        for trial in range(11):
            for exe in ([agent, baseline] if trial % 2 else [baseline, agent]):
                start = perf_counter()
                out = run([exe, 'replay', source, profile, '--telemetry'], check=True,
                          capture_output=True, timeout=30).stdout
                elapsed = perf_counter() - start
                if reference is None:
                    reference = out
                assert out == reference
                if trial:
                    durations[exe].append(elapsed)
        assert reference.count(b' frame ') == 25000  # 125 ms mailbox throttle
        print('50k healthy inputs at 10 Hz, identical telemetry bytes', len(reference))
        for name, exe in [('baseline', baseline), ('candidate', agent)]:
            print(name, 'median wall ms including spawn and pipe', round(1000*median(durations[exe]), 2))


if __name__ == '__main__':
    with TemporaryDirectory() as folder:
        exercise(Path(folder))

