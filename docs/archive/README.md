# docs/archive

Documents that are no longer current documentation, kept as written. Nothing
here describes RustyNES as it is: for that, start at [`../STATUS.md`](../STATUS.md)
and [`../index.md`](../index.md). The tree is excluded from the documentation site
(`mkdocs.yml`, `exclude_docs`) and from markdownlint (`.markdownlintignore`).
A file moved here keeps its text; only link targets were changed, so that its
links still resolve from the new place.

| Path | What it is | Why it is here |
|---|---|---|
| `legacy-v0.8-docs/`, `legacy-v0.8-*.tar.gz` | the documentation and scratch of the v0.8 line | replaced when the core was re-cut as v1.0.0 |
| `synth-specs/` | the briefs and UX specifications written for the v1.0.0 synthesis and the releases just after it | done; the work they asked for is in the subsystem docs and `../frontend.md` |
| `mister-history-v2.5-to-v3.0.md` | how the MiSTer co-simulation boundary was built, v2.4.1 to v3.0.x | frozen; the current boundary is `../mister.md` |
| `v1.0.0-synthesis-handoff-2026-06-13.md` | the v1.0.0 release, GitHub Pages and CI hand-off of 2026-06-13 | a dated record; still worth reading before touching CI, Pages or release tooling (`AGENTS.md`) |
| `ios/ios-v1.9.9-readiness.md`, `ios/ios-v2.0.5-readiness.md` to `ios/ios-v2.0.8-readiness.md` | the iOS readiness checklists of v1.9.9 and v2.0.5 to v2.0.8 | dated records; the current iOS document is `../ios.md` |
| `mobile/mobile-v2.7.4-device-checklist.md` | the v2.7.4 device checklist | folded into `../mobile-v2.9.3-run-sheet.md` at v3.1.0, which stays the device sheet for the hardware run |
| `hd-pack-troubleshooting-2026-06.md` | a working note on an HD pack whose backgrounds rendered wrongly (2026-06) | the fault was fixed in the HD-pack parity work (`../STATUS.md`); renamed so the file name no longer carries a game title |
| `testing/milestone-8-test-rom-fixes-v0.7.0.md` | the test-ROM fixes of milestone 8, v0.7.0 (2025-12) | a pre-v1.0.0 record |
| `testing/v1.6.0-e-mapper-coverage-2026-06-18.md` | the mapper-coverage snapshot of v1.6.0-e | a dated record; current coverage is in `../STATUS.md` and `../mappers.md` |
| `dev-architecture-decisions-2025-12-30.md` | the architecture notes of the original port (2025-12-30) | part of the provenance record (`../provenance-failure-postmortem.md`, `../originality-and-provenance.md`); the current decisions are in `../adr/` |
