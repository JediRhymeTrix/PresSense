# Contributing

Run CMake and CTest as shown in the README. Add a replay session or a focused test when changing handling of sensor evidence, USB errors, timing, or display transitions. Replay fixtures should use synthetic data. Match changes to the smallest verified hardware target and record tested Windows, firmware and monitor modes. Document provenance and notice requirements before importing any third-party material.

Keep PRs focused. Include the exact checks run and any behavior that needs a physical Windows bench. The hardware trial is manual. CI runs portable checks and compile checks without a connected radar or monitor.
