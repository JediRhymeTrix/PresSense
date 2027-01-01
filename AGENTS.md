# Working on PresSense

Read [the developer handbook](docs/developer.md) before changing a device, packaging or profile boundary. Use a clean topic branch based on the intended integration commit. Preserve other checkouts and dirty files.

Use the [`suat` skill](https://github.com/JediRhymeTrix/the-skill-gap) from The Skill Gap suite for Synthetic UAT (S.UAT, pronounced “swat”). See [the developer handbook](docs/developer.md) for the workflow.

For diagnostics, use the [shared schema 2 reference](docs/protocol.md#shared-diagnostics-schema-2). Check `availability` before interpreting the redacted snapshot. Keep a missing observation distinct from a measured zero, and a baseline distinct from events in the current capture. Preserve the separate capture and local share controls, redaction and enum names in the serializer. Test delayed rows across a restart and permission withdrawal without a focus change. Distinguish startup cleanup, steady-state collection and explicit capture or sharing in resource reports.

Follow the [PresSense UX standard](docs/developer.md#pressense-ux-standard) for changes to the desktop, tray and setup guides. In each independent review, record the visible UX consistency check or explain why it does not apply.

1. Identify the user action and the process that owns it. Follow [the flow diagrams](docs/flows.md) and read the tests covering that boundary.
2. Reproduce with the smallest synthetic input. Add both a successful case and the closest failure. Run the relevant local commands in the handbook. Keep the original guard unless the requirement explicitly changes it.
3. Keep missing reports distinct from absence. Never grant permission to apply a draft from replay, stale evidence, a previous session or a different route. Keep device selection explicit and abort ambiguous operations. Do not retry an uncertain hardware write.
4. Keep live ports, camera, power, login, lock, monitor writes, global shortcuts and flashing outside automation unless separately authorized. Run the demo or use a disposable profile. Portable mode isolates profile storage only.
5. Edit canonical guides in docs. Rebuild the site and verify staged guides. Update the changelog, compatibility notes and decisions when applicable. Do not check in generated site output, binaries, captures, logs, profile data, serials, tokens or machine paths.
6. Report commit, commands, results, skipped checks and hardware limits separately. A passing build cannot establish a physical outcome. Keep test reports local and sanitize reproduction steps. Open a PR for review. Release, publication, repository access changes and deployments need their own scope.
