# Security Policy

## Supported Versions

The current release is **v3.8.3 "Straightedge"**. Built on **v3.8.2 "Fairlead"** and **v3.8.1 "Whetstone"** and **v3.8.0 "Slipstream"** and **v3.7.6 "Readback"** and **v3.7.5 "Sideband"** and **v3.7.4 "Mosaic"** and **v3.7.3 "Hallmark"** and **v3.7.2 "Welcome"** and **v3.7.1 "Imprint"** and **v3.7.0 "Spindle"** and **v3.6.2 "Latchkey"** and **v3.6.1 "Threshold"** and **v3.6.0 "Octave"** and **v3.5.1 "Reprise"** and **v3.5.0 "Chorus"** and **v3.4.2 "Countersign"** and **v3.4.1 "Beacon"** and **v3.4.0 "Waypoint"** and **v3.3.0 "Plumbline"** and **v3.2.0 "Confluence"** and **v3.1.0 "Bellwether"** and **v3.0.1 "Mortar"** and **v3.0.0 "Cornerstone"** and **v2.9.9 "Ballast"** and **v2.9.8 "Vanguard"** and **v2.9.7 "Tandem"** and **v2.9.6 "Roster"** and **v2.9.5 "Caliper"** and **v2.9.4 "Plumb"** and **v2.9.3 "Handset"** and **v2.9.2 "Candidate"** and **v2.9.1 "Hone"** and **v2.9.0 "Survey"** and **v2.8.4 "Tether"** and **v2.8.3 "Rivet"** and **v2.8.2 "Solder"** and **v2.8.1 "Gasket"** and **v2.8.0 "Bulkhead"** and **v2.7.6 "Recount"** and **v2.7.5 "Tally"** and **v2.7.4 "Pocket"** and **v2.7.3 "Hearth"** and **v2.7.2 "Bankroll"** and **v2.7.1 "Keepsake"** and **v2.7.0 "Palisade"** and **v2.6.23 "Pulse"** and **v2.6.22 "Rigging"** and **v2.6.21 "Steward"** and **v2.6.20 "Telltale"** and **v2.6.19 "Accession"** and **v2.6.18 "Errata"** and **v2.6.17 "Terminus"** and **v2.6.16 "Interlock"** and **v2.6.15 "Warrant"** and **v2.6.14 "Docket"** and **v2.6.13 "Slack"** and **v2.6.12 "Groundwork"** and **v2.6.11 "Exposure"** and **v2.6.10 "Inference"** and **v2.6.9 "Abeyance"** and **v2.6.8 "Arrears"** and **v2.6.7 "Detent"** and **v2.6.6 "Chassis"** and **v2.6.5 "Muster"** and **v2.6.4 "Rubric"** and **v2.6.3 "Mainspring"** and **v2.6.2 "Witness"** and **v2.6.1 "Interleave"** and **v2.6.0 "Assay"** and **v2.5.9 "Overture"** and **v2.5.8 "Blanking"** and **v2.5.7 "Collimation"** and **v2.5.6 "Vestige"** and **v2.5.5 "Raster"** and **v2.5.4 "Escapement"** and **v2.5.3 "Hysteresis"** and **v2.5.2 "Dormant"** and **v2.5.1 "Retrace"** and **v2.5.0 "Rungwork"** and **v2.4.9 "Plumbline II"** and **v2.4.8 "Palimpsest"** and **v2.4.7 "Keystone"** and **v2.4.6 "Abacus"** and **v2.4.5 "Compass"** and **v2.4.4 "Ignition"** and **v2.4.3 "Touchstone"** and **v2.4.2 "Cairn"** and **v2.4.1 "Fabric"**, which also carries the never-tagged v2.4.0 "Concordance". RustyNES ships from `main` on a
rolling patch cadence rather than maintaining long-lived release branches, so
security fixes land in the next patch release rather than being backported.
Report against the latest release or `main`.

| Version       | Supported | Notes |
| ------------- | --------- | ----- |
| main          | Yes       | Where fixes land first |
| 3.8.x         | Yes       | The current line |
| 3.7.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 3.6.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 3.5.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 3.4.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 3.3.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 3.2.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 3.1.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 3.0.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 2.9.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 2.8.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 2.7.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 2.6.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 2.5.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 2.4.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 2.3.x         | Partial   | Fixes are shipped forward into the current line, not backported |
| 2.0.x - 2.2.x | Partial   | Fixes are shipped forward into the current line, not backported |
| < 2.0         | No        | Predates the v2.0.0 "Timebase" scheduler rewrite; save-state and movie epochs differ (ADR 0028) |

Two boundaries are worth stating explicitly, because they change what a report
means rather than merely how old it is:

- **Three releases break formats by design.** v2.0.0 "Timebase" (ADR 0003 /
  ADR 0028), v2.9.8 "Vanguard" and v3.0.0 "Cornerstone" (ADR 0043 / 0044 /
  0045). A `.rns` save state or `.rnm` movie written before the current
  format is refused with a clear error rather than reinterpreted, so a parsing
  report against an older format is not reproducible against a current build
  by design. From v3.0.0 a movie or netplay peer from another emulation epoch
  is refused the same way.
- **v2.2.9** relicensed the project to **GPL-3.0-or-later** (ADR 0036). That is
  a licensing correction, not a SemVer break — no public API or format moved.
  From v3.8.0 the whole is GPL-3.0-only (ADR 0054, ADR 0055), for the same kind of reason.

## Security Considerations for Emulators

While emulators primarily execute untrusted code in a sandboxed environment (the emulated NES hardware), several security considerations apply to RustyNES:

### ROM File Parsing

ROM files (iNES, NES 2.0, NSF, etc.) are untrusted input that must be parsed safely:

- **Buffer overflows**: ROM parsers must validate all size fields and prevent out-of-bounds access
- **Integer overflows**: Calculations involving ROM sizes must be checked
- **Malformed headers**: Invalid or malicious headers should be rejected gracefully

### Save State Deserialization

Save states contain serialized emulator state that could be crafted maliciously:

- **Arbitrary code execution**: Never deserialize Rust code or function pointers
- **Memory corruption**: Validate all pointers and sizes before restoring state
- **Resource exhaustion**: Limit maximum save state sizes

### Network Features (Netplay)

RustyNES ships rollback netplay (UDP native + WebRTC browser), which introduces additional attack vectors:

- **Denial of service**: Rate limiting and connection validation required
- **State manipulation**: All netplay state must be validated and checksummed
- **Privacy**: Player information and IP addresses must be handled carefully

### Scripting (Lua)

The desktop application runs Lua scripts the player loads (the `scripting` feature, in the
released programs; `docs/scripting.md`). A script is somebody else's program, so it runs in a
sandbox:

- **Filesystem access**: Lua's `io`, `os` and loaders are not there. All scripts share one data folder, whose path they can ask for; without `io` they cannot open it
- **Network access**: The `comm` table (TCP, HTTP, WebSocket, shared memory) is carried out by the application, not by Lua
- **Resource limits**: Each call has an instruction budget, and a script's memory and its log are bounded
- **What it can do**: Read and write the emulated machine's memory, which is what scripts are for

### External Libraries

RustyNES depends on external crates that may have their own vulnerabilities:

- **FFI bindings**: rcheevos (RetroAchievements) uses unsafe FFI; so do the libretro, Android, iOS and co-simulation boundaries
- **Dependency audits**: `cargo audit` and `cargo deny` run in CI (`security.yml`)
- **WASM security**: WebAssembly builds must not expose local filesystem

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues.**

### How to Report

Send security vulnerability reports to:

**Email**: <parobek@gmail.com>

**Subject**: `[SECURITY] RustyNES - Brief Description`

### What to Include

Please provide the following information:

1. **Description**: Detailed description of the vulnerability
2. **Impact**: What could an attacker accomplish by exploiting this?
3. **Reproduction**: Step-by-step instructions to reproduce the issue
4. **Proof of Concept**: If applicable, a minimal test case or exploit
5. **Affected Versions**: Which versions of RustyNES are affected
6. **Suggested Fix**: If you have ideas for how to fix it (optional)

### Example Report Template

```text
Subject: [SECURITY] RustyNES - Buffer Overflow in iNES Header Parser

Description:
A buffer overflow exists in the iNES header parser when processing
oversized PRG ROM size fields.

Impact:
An attacker could craft a malicious .nes file that causes RustyNES
to crash or potentially execute arbitrary code.

Reproduction:
1. Create a .nes file with iNES header byte 4 set to 0xFF
2. Load the file in RustyNES
3. Observe out-of-bounds memory access

Proof of Concept:
[Attached: malicious.nes]

Affected Versions:
- main branch as of commit abc123
- All unreleased versions

Suggested Fix:
Add bounds checking in rom_loader.rs at line 42 before allocating
PRG ROM buffer.
```

### Response Timeline

- **Initial Response**: Within 48 hours (acknowledgment of report)
- **Triage**: Within 5 business days (severity assessment)
- **Status Update**: Weekly until resolved
- **Fix Development**: Depends on severity (see below)
- **Public Disclosure**: After fix is released (coordinated disclosure)

### Severity Levels

| Severity | Response Time | Description |
|----------|---------------|-------------|
| **Critical** | 24-48 hours | Remote code execution, arbitrary file access |
| **High** | 3-7 days | Denial of service, memory corruption |
| **Medium** | 1-2 weeks | Information disclosure, resource exhaustion |
| **Low** | 2-4 weeks | Minor security issues with limited impact |

### What to Expect

1. **Acknowledgment**: We'll confirm receipt of your report
2. **Investigation**: We'll investigate and validate the issue
3. **Fix Development**: We'll develop and test a fix
4. **Disclosure**: We'll coordinate public disclosure with you
5. **Credit**: We'll credit you in the security advisory (unless you prefer to remain anonymous)

### Coordinated Disclosure

We follow responsible disclosure practices:

- **Embargo Period**: Typically 90 days from initial report
- **Early Disclosure**: If actively exploited in the wild, we may release earlier
- **Credit**: Security researchers will be credited in the advisory
- **CVE Assignment**: Critical/High severity issues will receive CVE identifiers

### Public Disclosure

After a fix is released, we will:

1. Publish a security advisory on GitHub
2. Name it under `### Security` in `CHANGELOG.md`
3. Credit the reporter (with permission)
4. Notify users through GitHub Discussions/Releases

### Hall of Fame

Security researchers who have responsibly disclosed vulnerabilities will be credited here:

(No vulnerabilities reported yet)

---

## Security Best Practices for Users

### ROM Sources

Only load ROMs from trusted sources:

- **Homebrew**: Download from official homebrew sites
- **Test ROMs**: Use official test ROM repositories (blargg, nestest, etc.)
- **Commercial ROMs**: Legal backups of games you own

### Save States

Save states should be treated as potentially malicious input:

- **Unknown Sources**: Don't load save states from untrusted sources
- **File Inspection**: Verify file sizes are reasonable (< 10 MB typical)
- **Backups**: Keep backups of important save files

### Netplay

When using netplay features:

- **Trusted Players**: Only connect to players you trust
- **Public Servers**: Be cautious with public netplay servers
- **Port Forwarding**: Understand the security implications of opening ports

### Lua Scripts

When using Lua scripting:

- **Script Review**: Review Lua scripts before running them
- **Trusted Sources**: Only use scripts from trusted authors
- **Permissions**: Pay attention to filesystem/network access requests

### Updates

Keep RustyNES updated:

- **Latest Version**: Use the latest stable release
- **Security Patches**: Apply security updates promptly
- **Release Notes**: Read release notes for security fixes

---

## Security Audits

RustyNES has not yet undergone a formal security audit. Community security reviews are welcome.

### Current Security Posture

- **Language**: Rust provides memory safety by default; the chip stack is `#![no_std]` + `alloc`.
- **Unsafe Code**: Minimized to OS and foreign-language boundaries: rcheevos in `rustynes-cheevos`, the libretro C API in `rustynes-libretro`, JNI in `rustynes-android`, the C ABI and Metal in `rustynes-ios`, the testbench C ABI in `rustynes-cosim` (outside the workspace), OS shared memory, thread priority and the process environment in `rustynes-frontend`, and one block in `rustynes-script` behind the opt-in `lua-debug` feature that loads Lua's `debug` library for the DAP debugger (ADR 0052; the library is removed from the script-visible globals before any script runs), each guarded by a `// SAFETY:` comment.
- **Fuzzing**: the cargo-fuzz targets in `fuzz/` (cartridges, save states, movies, patches, netplay messages, register writes) run in CI from a fixed seed.
- **Dependency Scanning**: `cargo audit` and `cargo deny` (`security.yml`) on every change of a manifest or the lockfile and on a schedule; Dependabot for the rest.
- **Static Analysis**: CodeQL, and clippy with warnings as errors.
- **WebAssembly**: the browser build has no access to local files but those the player picks.

---

## Contact

- **Security Issues**: <parobek@gmail.com>
- **General Issues**: [GitHub Issues](https://github.com/doublegate/RustyNES/issues)
- **Discussions**: [GitHub Discussions](https://github.com/doublegate/RustyNES/discussions)

---

**Thank you for helping keep RustyNES and its users safe!**
