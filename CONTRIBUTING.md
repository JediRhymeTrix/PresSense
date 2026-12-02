# Contributing

Build and run CTest and the desktop smoke test in the [desktop guide](docs/desktop.md). Use the locked Rust graph. Keep replay fixtures synthetic and describe the hardware a change touches. Changes to display selection, sensor framing, ownership, or animation should state how the display restores after failure or disconnect.

PRs should include the exact checks run, which parts were tested through the application, and what needs a physical bench. Review licenses and add notices before importing external code. PresSense currently accepts contributions and redistribution only with the repository owner's approval.
