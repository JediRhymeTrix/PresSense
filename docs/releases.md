# Private builds and releases

PresSense is private pending the owner’s licensing decision. Review notices in [prior work](prior-work.md) before sharing source or binaries. Repository access is required to download private GitHub Actions artifacts.

The CI workflow builds and verifies portable packages. It runs the desktop self-test from the staging folder beside its native agent before any artifact upload. Keep both executables together. Windows archives use ZIP and Unix archives preserve executable mode in tar.gz. Linux packages provide desktop replay, profile and group-plan validation. Display actuation remains a Windows/macOS experiment.

For a private experimental release, verify the archive and exact source commit, check the platform CI job, and record native checks and physical hardware limits. Publish checksums and supported platforms with any approved tagged release. Current packages are unsigned and intended for testing. Firmware writes, automatic updates, DDC/CI brightness writes and monitor standby are outside this release path. No Actions job automatically creates a GitHub Release.
