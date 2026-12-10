//! macOS `CoreAudio` HAL, `VoiceProcessingIO`, and virtual microphone backend.

pub(crate) mod hal_devices;
pub(crate) mod virtual_mic_hal;
pub(crate) mod vpio;

pub(crate) use hal_devices::{enumerate_input_devices, inspect_default_output_device};
pub(crate) use virtual_mic_hal::{
    inspect as inspect_virtual_mic, run_loopback as run_virtual_mic_loopback,
    LiveHalWriter as LiveVirtualMicWriter,
};

#[cfg(not(feature = "mock-manifest"))]
pub(crate) fn default_manifest_relative_paths() -> &'static [&'static str] {
    &["drivers/macos-blackhole/generated/device-manifest.json"]
}
