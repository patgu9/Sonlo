# Project Agent Guide

## Conventions

- `docs_root`: `doc`
- `product_design_lang`: `zh`
- `engineering_docs_lang`: `en`
- The architecture source of truth is `doc/architecture/architecture.md`.
- Before running the checks, set `export PATH="$HOME/.cargo/bin:$PATH"`.

## Rule Table

| Rule | Enforced by |
| --- | --- |
| Pass formatting, Clippy, rustdoc, script, license, and architecture checks. | `./scripts/lint.sh` |
| Pass locked workspace tests with default features. | `cargo test --workspace --locked` |
| Pass locked workspace tests with default features disabled. | `cargo test --workspace --no-default-features --locked` |
| Keep crate dependencies one-way and define canonical traits in `sonlo-core`. Route CLI mic capture through `PhysicalMicCapture` and CoreAudio HAL operations through `sonlo-audio`. | `scripts/check-architecture.py` |
| Inherit workspace lints. Forbid unsafe code in pure Rust crates and keep production lint exceptions within the expiring allowlist. | `scripts/check-architecture.py` |
| Keep Apache-2.0 code isolated from copyleft code. | `./scripts/lint.sh` |
| Keep locks, allocations, and blocking I/O out of real-time callbacks. On screen lock, release PTT and mute physical capture before teardown. | `scripts/check-architecture.py` |
| Keep credentials scoped and zeroized, omit voiceprint overrides, and follow test hygiene rules. | `scripts/check-architecture.py`, `cargo test --workspace --locked` |
| Keep this rule table within 50 lines and refer to existing repo paths. | `scripts/check-architecture.py` |
| Track docs in Git. Read the architecture and any active design docs first. Consult archived or planned docs when tracing a declared baseline. | judgment call |
| Use Red-before-Green TDD. For a new architecture gate, prove the failure on a historical bad commit and verify the fixed commit. | judgment call |
| Use a working branch. Keep `main`, `master`, `develop`, and `release/*` protected. Obtain explicit human approval before marking a design `APPROVED`, pushing, merging, or promoting planned docs to active. | judgment call |
| Sync docs and code before review. Keep review and QA read-only on product code and use the same clean commit. Use a fresh reviewer from a different model vendor when available. | judgment call |
| Inspect high-risk changes and audio helpers for indirect violations that the architecture checker cannot detect. | judgment call |
