# What a macOS input route proves

## Controlled check

Measured on macOS 27.2.1 with the installed Sonlo driver. A parent observed only itself and a client it launched. The client opened the visible device by [main UID](../../drivers/macos-blackhole/generated/device-manifest.json), with microphone access already granted and the device idle. Its I/O callback returned immediately without inspecting buffers. No meeting app, physical microphone, system setting, process tap or recording was involved.

For a repeat check, use the public Core Audio selectors in the macOS SDK's `AudioHardware.h`:

1. Resolve `SonloVirtualMic_UID` with `kAudioHardwarePropertyTranslateUIDToDevice`. Exclude the hidden writer. Read `kAudioDevicePropertyDeviceIsRunningSomewhere` on the device.
2. Resolve each controlled PID with `kAudioHardwarePropertyTranslatePIDToProcessObject`. Check the returned PID and read [kAudioProcessPropertyIsRunningInput](https://developer.apple.com/documentation/coreaudio/kaudioprocesspropertyisrunninginput).
3. Read [kAudioProcessPropertyDevices](https://developer.apple.com/documentation/coreaudio/kaudioprocesspropertydevices) with `kAudioObjectPropertyScopeInput`. Compare the device ID with the resolved main device. Query output and global scopes as controls. Apple's [Swift devices property](https://developer.apple.com/documentation/coreaudio/audiohardwareprocess/devices) describes output.
4. Sample once per row, 250 ms after each client handshake. Start and stop only the client's own I/O with `AudioDeviceStart` and `AudioDeviceStop`. Read the observer while the client runs. The delay is a fixture detail, with no timing guarantee.

| Observed process | Device running anywhere | Active input | Input list | Output list | Global scope list |
| --- | --- | --- | --- | --- | --- |
| Client before start | 0 | 0 | Empty | Empty | Empty |
| Client running | 1 | 1 | Sonlo only | Empty | Empty |
| Observer during client I/O | 1 | 0 | Empty | Empty | Empty |
| Client after stop | 0 | 0 | Empty | Empty | Empty |

## Decision

The device flag applies across processes. The process flag says some input is active. Only the input list identified Sonlo for this controlled PID. The same observations could describe a microphone test in one tab while a second tab has a muted call. These properties give no call ID. A missing helper, several inputs, an aggregate device, a stale PID, a failed read or an empty list cannot establish a wrong selection.

Keep the [manual check](product-design.md) in the audio page. The existing snapshot reports driver readiness and Sonlo's own route. It has no call identity. Leave process queries in the isolated experiment. This result covers one OS and driver setup. It does not validate any meeting vendor, browser, older OS or audio delivery to another participant.
