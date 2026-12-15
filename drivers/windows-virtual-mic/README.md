# Windows virtual microphone

Windows is unsupported. This directory contains documentation only. There is no driver, generated manifest, installer, or supported loopback path. The [desktop shell notes](../../apps/windows/README.md) describe the related audio and session constraints.

## Previous design constraints

The proposed design considered SysVAD and an audio processing object. TR24 requires exactly one visible, capture-only `Sonlo Virtual Mic` endpoint for conferencing apps and an isolated, hidden writer for translated audio. Never allow a shared duplex fallback. Keep the driver out of the app and Rust crates.

TR27 requires a deterministic `generated/device-manifest.json` matching `sonlo-core::DeviceManifest`. Use `schema_version = 1`, distinct stable `main_device_uid` and `mirror_device_uid`, `expected_visible_count = 1`, `isolation_mode = "visible_readonly_mic_plus_hidden_writer"`, and `duplex_fallback_allowed = false`. Record endpoint names, channels, version, provenance, license, and the binary SHA-256.

## Restoring support

1. Select a GPL-3.0-only compatible driver design. Build and sign the package and generate the manifest from the shipped binary. Verify its hash and endpoint identities. Reject missing, stale, mismatched, or duplex manifests during device qualification.
2. On a clean machine, record the system and communications defaults for playback and recording. Install and upgrade the signed driver. Verify the signature, unchanged defaults, and one visible microphone after each operation and reboot.
3. Restore backend discovery and loopback checks. Send a known signal to the hidden writer and record it through the visible microphone in a conferencing client. Confirm ordinary playback does not enter the recording and the client cannot select the writer. Exclude both endpoints from physical input selection. Detect a virtual default input before starting capture.
4. Test failed-install rollback and uninstall. Verify the package and endpoints are gone after reboot, prior defaults remain intact, and the app reports the driver as unavailable.
