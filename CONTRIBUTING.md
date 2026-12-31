# Contributing

Build and run CTest and the desktop smoke test in the [desktop guide](docs/desktop.md). Use the locked Rust graph. Keep replay fixtures synthetic and describe the hardware a change touches. Changes to display selection, sensor framing, ownership, or animation should state how the display restores after failure or disconnect.

PRs should include the exact checks run, which parts were tested through the application, and what needs a physical bench. Review licenses and add notices before importing external code. PresSense currently accepts contributions and redistribution only with the repository owner's approval.

Start with the [developer handbook](docs/developer.md). Use the [shared diagnostics schema](docs/protocol.md#shared-diagnostics-schema-2) for diagnostic reports and fixtures. Branch from current main, include a failing example and keep unrelated changes separate. Update the affected contributor and agent guidance alongside user-facing docs in the same approved change, and add a decision record when a new boundary or tradeoff affects other platforms. Use the [developer handbook](docs/developer.md#synthetic-uat-suat-pronounced-swat) and [release guide](docs/releases.md#productization-and-beta-promotion) as the sources of truth for S.UAT, evaluator acceptance, and promotion. Open a pull request with the exact tested commit and rollback plan.
