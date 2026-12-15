# Sonlo desktop application

[macOS](./macos/) is the supported desktop shell. The SwiftUI and AppKit app manages the menu bar, push-to-talk hotkey, screen lock and sleep events, Keychain access, and transcripts.

The app exchanges JSON Lines with the bundled `sonlo-engine` helper over standard input and output. The helper lives in [sonlo-ffi](../crates/sonlo-ffi/) and uses `NativeAppEngine` to control [sonlo-runtime](../crates/sonlo-runtime/). The [virtual microphone driver](../drivers/README.md) runs outside the application. These components use GPL-3.0-only.

[Windows design notes](./windows/README.md) are documentation only. Windows is unsupported.
