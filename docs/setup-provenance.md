# Setup runtime provenance

Portable desktop archives include Astral uv 0.14.0, MIT and Apache-2.0 notices, and both PresSense firmware payloads. CI checks each uv platform archive against the official release SHA-256, verifies the notice files, and binds a resource digest index to the desktop build. The wizard verifies the selected resource bytes and the firmware manifest before addressing USB. [uv source, release binaries and licenses](https://github.com/astral-sh/uv/releases/tag/0.14.0)

On demand, uv installs managed CPython 3.12.16 from the hash-pinned Python Build Standalone catalog embedded in that release. It prepares a separate per-profile environment using the exact PyPI SHA-256 lock lists in `desktop/resources`. Espressif esptool 4.9.0 is acquired as unmodified source from PyPI into that local environment. The desktop archive does not vendor or redistribute it. [Managed Python catalog](https://github.com/astral-sh/uv/blob/0.14.0/crates/uv-python-managed/download-metadata.json) · [Espressif source distribution](https://pypi.org/project/esptool/4.9.0/)

The runtime is used only during a setup job. The verified package, installed firmware checks and confirmation precede writes. Normal Prerelease downloads remain unsigned. The existing signed local update feed still verifies its trusted signature, board, image digest and version before allowing an external candidate.
