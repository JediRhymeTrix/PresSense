# Buffered telemetry repaint experiment

Unmerged experiment against `9341acbbd364986515ccf5c6a7037f53ec020333`. The desktop consumes a complete, already-buffered detail for the same epoch and timestamp with its sample. It never waits for a second line. The agent, subscription policy, wire format and classifier are unchanged.

## Reproduce offline

Use a disposable checkout of this branch, Bash, Debian 13 x86-64, GCC 14.2, Python 3, Rust 1.88 and cached locked desktop dependencies. The commands append a temporary counter test only in that disposable copy. No serial port, camera, window or display backend is needed.

```bash
set -eu
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
test_desktop() {
  (cd desktop && cargo test --config 'profile.test.package.pressense-desktop.opt-level=1' --locked --offline "$@")
}
test_desktop
g++ -O2 -DNDEBUG -std=c++20 -pthread -U__linux__ -DPRESSENSE_VERSION='"0.2.0-alpha.13"' -Isrc \
  src/{main,presence,presets,effects,display_groups,presence_actions,camera_presence}.cpp -o replay-agent
python3 - <<'PY' > synthetic.replay
from pathlib import Path
rows = Path('tests/fixtures/room.replay').read_text().splitlines()
samples = {int(r.split()[0]): r.split()[1] for r in rows if r.startswith(('1510 ', '1800 '))}
for i in range(60000):
    print(i * 200, samples[1510 if i % 30 < 15 else 1800])
PY
./replay-agent replay synthetic.replay tests/fixtures/fast.conf --telemetry > pairs.txt
echo 'd1a23cf5c0e4914903109653c8accab18d4254f10f5e8f8520434f4591c4782f  pairs.txt' | sha256sum -c -
cat >> desktop/src/native.rs <<'RS'
#[test]
fn request_counts() {
    let data = include_bytes!("../../pairs.txt");
    for cap in [8192, 256, 32] {
        for opt in [false, true] {
            let publish = Mutex::new(Inbox::default());
            publish.lock().unwrap().set_view(true);
            let mut reader = BufReader::with_capacity(cap, &data[..]);
            let mut calls = 0;
            if opt {
                receive_telemetry(reader, &publish, || calls += 1);
            } else {
                // Parent reader with the repaint call replaced by a counter.
                let mut buffer = Vec::with_capacity(256);
                while matches!(telemetry::line(&mut reader, &mut buffer), Ok(true)) {
                    if let Some((epoch, _, event)) = telemetry::parse(&buffer) {
                        if publish.lock().is_ok_and(|mut i| i.accept(epoch, Instant::now(), event)) {
                            calls += 1;
                        }
                    }
                }
            }
            println!("cap={cap} opt={opt} calls={calls}");
        }
    }
}
RS
test_desktop -- --exact native::request_counts --nocapture
```

## Observed

64 desktop tests passed before temporary instrumentation. The separate counter test passed. Counts exclude the common EOF wake.

| Reader capacity in bytes | Parent requests | Paired requests |
| ---: | ---: | ---: |
| 8192 | 120002 | 60307 |
| 256 | 120002 | 69791 |
| 32 | 120002 | 120002 |

Synthetic input alternates 15 occupied and 15 empty reports at 200 ms **simulated** intervals. In-memory chunk boundaries differ from OS pipe reads. At 8192 bytes requests fell 49.7%. Split pairs can yield no savings. egui may already coalesce requests.

For context, the separate accelerated agent runs compared recovery `a46a58918014bfe006d963b324070a34061dab2e` with frozen QA, both **before** this desktop change. Median child CPU was 45.05 vs 45.38 ms without telemetry and 164.52 vs 201.23 ms with telemetry (4,630,964 vs 7,135,403 bytes). Run the same replay with and without `--telemetry` on both revisions, pin to one common CPU, drain stdout to memory, alternate order and discard one warm-up before seven measurements. Use child getrusage differences at exit, no periodic recorder. Empty child CPU was about 1 ms. These are throughput costs for accelerated replay. Neither the request counts nor the agent measurements establish real-time CPU, GPU redraws, memory, wake latency or any Windows acceptance target.
