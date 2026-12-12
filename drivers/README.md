# Sonlo Virtual Audio Drivers (`drivers/`)

This directory isolates OS-specific out-of-process virtual microphone drivers and their build/install scripts from the Rust crates (`crates/`) and native application shells (`apps/`). The entire Sonlo project is unified under **GPL-3.0-only** while preserving this out-of-process driver boundary.

## Platforms

- [`drivers/macos-blackhole/`](./macos-blackhole/NOTICE): Custom macOS CoreAudio AudioServerPlugIn virtual microphone (`Sonlo Virtual Mic` + hidden writer endpoint) enforcing TR24 read-only / write-only isolation.
- [`drivers/windows-virtual-mic/`](./windows-virtual-mic/README.md): Planned Windows virtual audio capture endpoint enforcing the same TR24 isolation contract and device manifest schema (`schema_version = 1`, `duplex_fallback_allowed = false`).

## Manifest Contract

Each driver outputs a deterministic `generated/device-manifest.json` consumed by `sonlo-audio` at runtime to qualify physical microphones and enforce anti-loopback rules.
