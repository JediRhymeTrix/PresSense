# Native telemetry serialization experiment

Private unmerged candidate directly from 9341acbbd364986515ccf5c6a7037f53ec020333. Compare the parent and this branch in separate directories under Debian 13 x86-64, GCC 14.2, Bash. Build both from their respective roots with Linux device backends excluded.

```bash
g++ -O2 -DNDEBUG -std=c++20 -pthread -U__linux__ -DPRESSENSE_VERSION='"0.2.0-alpha.13"' -Isrc src/{main,presence,presets,effects,display_groups,presence_actions,camera_presence}.cpp -o agent
./agent --version
sha256sum agent
# From the experiment checkout, substitute the parent executable path
python3 tools/bench/native_replay.py ../parent/agent ./agent
```

The driver pins to one allowed CPU and alternates order, discarding one warm-up before ten measured repetitions per executable. It drains stdout into memory, checks exact bytes outside timing and reads child CPU at exit. No periodic sampler. Synthetic 50,000 reports at simulated 200 ms intervals alternate 15 occupied and 15 empty using room.replay and fast.conf. This measures accelerated CLI throughput with pipe backpressure.

| Mode | Parent median CPU / wall ms | Experiment median CPU / wall ms | Bytes each |
| --- | ---: | ---: | ---: |
| Plain | 35.62 / 36.30 | 35.47 / 36.17 | 184483 |
| Telemetry | 137.95 / 190.46 | 96.55 / 138.92 | 5926748 |

Telemetry stdout SHA-256 for both was `1e047f723b72cbba8994610f1eae3c5e738254ceae63c35a4ef974f3b6399a17`. The formatter trades a reserved record string for fewer stream operations, retaining the existing single flush per record. The live writer remains separate from sensor ingestion. No change to the UI reader.

## Why the older workload differs

All tested binaries report 0.2.0-alpha.13. Recovery a46a58918014bfe006d963b324070a34061dab2e and parent share CMakeLists.txt and CI workflow blobs. Locally compiled Linux binaries:

| Build | Bytes | SHA-256 |
| --- | ---: | --- |
| Recovery | 185816 | 187b833d1b208eec77c81577bb557219f63e96ce6b0e5e8a4127218081113fc2 |
| Parent | 190008 | d10381708ef53a0b0994dcf8599216f192c49027c31aeddd6a174ee10576fdee |
| Experiment | 194392 | 184fa37cda2ae9546af618155ef7137d0443335b6d56f54eee1f9628148a51ab |

Recovery emits 3848969 telemetry bytes. A separate diagnostic comparison omitted only the detail insertion at parent desktop_bridge.hpp lines 159–161 in a disposable control. In a four-way run (same driver order recovery, parent, control, experiment then reversed), removing the 50000 detail lines from parent and experiment **after timing** yielded identical bytes across all four. CPU medians respectively 133.27, 138.88, 124.74 and 92.92 ms. This supports a measurable serialization cost with variation between runs. Never remove detail from production. The standard driver deliberately rejects mismatched outputs.

The original room fixture also matched parent byte for byte in plain, telemetry, trace-power, trace-actions and trace-fade modes. A synthetic desktop pipe test exercised maximum epoch, camera status, pause/resume and resubscription. No real Windows package, live latency, memory or device result is inferred. Repeat on exact Windows release binaries with identical flags, stdout sink and executable hashes before acceptance.
