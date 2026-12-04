# ADR-001: Unidirectional Crate Boundaries and GPLv3 Driver Isolation

- Status: APPROVED
- Date: 2026-12-04
- Approval: v1 | 2026-12-04 | User | Chat approval ("APPROVED")
- Supersedes: None
- Related Invariants: INV-1, INV-2, INV-3, INV-5

## Context

Sonlo combines cross-platform domain logic, real-time audio processing, cloud WebSocket I/O, and a macOS virtual microphone driver from GPL-3.0-only BlackHole. The Apache-2.0 workspace must stay testable without hardware drivers and avoid circular dependencies. It must also keep copyleft driver code separate from application crates.

## Options Considered

The table compares the three crate-layout and driver-isolation options.

| Option | Core Approach | Tradeoffs and Rejection Reason |
| --- | --- | --- |
| A: Four unidirectional Apache-2.0 crates plus out-of-process GPLv3 driver | Define canonical traits in pure-Rust `sonlo-core`, isolate `sonlo-audio` and `sonlo-ai`, compose in `sonlo-cli`, and decouple `drivers/macos-blackhole` through `device-manifest.json`. | Adds a small manifest loader and trait indirection, but keeps domain tests fast, hardware-free, and license-clean. |
| B: Single monolithic Rust crate with embedded C/ObjC driver code | Compile domain logic, audio, networking, and virtual-mic driver sources inside one crate or shared build unit. | Rejected because linking or bundling GPLv3 code contaminates the Apache-2.0 core and couples unit tests to macOS audio hardware. |
| C: Standard full-duplex BlackHole driver without hidden writer isolation | Ship an unmodified full-duplex virtual audio device visible as both input and output to macOS apps. | Rejected because macOS or users can pick the virtual mic as default output or input, causing feedback loops and audio hijacking. |

## Decision

Adopt Option A. Keep `sonlo-core` free of platform I/O, and isolate `sonlo-audio` and `sonlo-ai` as sibling trait adapters. Build `drivers/macos-blackhole` as an out-of-process CoreAudio `AudioServerPlugIn` exposing one visible read-only input (`Sonlo Virtual Mic`) and one hidden write-only endpoint (`Sonlo Virtual Mic Writer`). Bind the two sides only through `drivers/macos-blackhole/generated/device-manifest.json` (`duplex_fallback_allowed: false`), with `mock-manifest` enabled only for driverless tests.

## Consequences and Non-Goals

- **Accepted costs:** Developers maintain canonical traits in `crates/sonlo-core/src/traits.rs` and keep `device-manifest.json` aligned with driver builds. Root driver install transactions (`install-transaction.sh`) run separately from Cargo builds.
- **Explicit non-goals:** Defining `crates/sonlo-ffi`, `apps/macos`, or a standalone runtime crate in v1 (`AQ1`); supporting full-duplex virtual audio devices.
- **Executable guardrails:** `scripts/check-architecture.py` (acyclic dependencies, `#![forbid(unsafe_code)]`, trait ownership, lockfile copyleft ban) and `./scripts/verify-licenses.sh` (GPL scan and `duplex_fallback_allowed: false` verification).

## Revisit Triggers

Reopen this ADR if Sonlo adds a native macOS shell (`apps/macos` and `crates/sonlo-ffi`). Reopen it also if Sonlo targets Windows or Linux drivers or replaces BlackHole with an Apache-2.0 driver.
