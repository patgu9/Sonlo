# Sonlo Virtual Audio Drivers (`drivers/`)

This directory isolates OS-specific virtual microphone drivers and their build/install scripts from the Apache-2.0 Rust crates (`crates/`) and native application shells (`apps/`).

## Platforms

- [`drivers/macos-blackhole/`](./macos-blackhole/README.md): Custom macOS CoreAudio AudioServerPlugIn virtual microphone (`Sonlo Virtual Mic` + hidden writer endpoint) enforcing TR24 read-only / write-only isolation.
- [`drivers/windows-virtual-mic/`](./windows-virtual-mic/README.md): Planned Windows virtual audio capture endpoint enforcing the same TR24 isolation contract and device manifest schema (`schema_version = 1`, `duplex_fallback_allowed = false`).

## Manifest Contract

Each driver outputs a deterministic `generated/device-manifest.json` consumed by `sonlo-audio` at runtime to qualify physical microphones and enforce anti-loopback rules.
