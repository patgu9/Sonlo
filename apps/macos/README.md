# Sonlo macOS Native App (`apps/macos/`)

GPL-3.0-only native macOS menu bar app built with **SwiftPM + SwiftUI + AppKit** (`LSUIElement = true`), coordinating with the local `sonlo-engine` helper binary over UTF-8 JSON lines.

## Highlights

- **Quiet Menu Bar Launch**: Starts in `.accessory` (`LSUIElement`) mode with a template waveform status icon (`waveform` idle, `waveform.circle.fill` active, `waveform.badge.mic` live speaking), no Dock icon, and no automatic microphone permission prompts or audio capture on startup.
- **Native Menu Bar Dropdown (`NSMenu`)**: Minimalist 3-group native macOS status bar menu for daily meeting control (configuration switches such as speaker monitor, hotkey, and idle HUD visibility stay in Settings):
  - **Session & Attention Group**: **打开 Sonlo…** (`⌘,`), **启动/停止翻译会话** toggle, plus conditional attention items when needed (mid-session **重启会话以生效**, missing-prerequisite setup items routing directly to the matching Settings page `音频` → `模型` → `通用`, and concise alert notices).
  - **Translation, audio and language**. **翻译服务** lists enabled models and marks the default. Choose **管理模型…** to open **模型**. Other controls include the **输入麦克风 >** submenu (preserving exact physical device names verbatim, offline device suffix, and **刷新设备列表**, updated in place while open) and **目标语言 >** submenu (13 quick languages backed by `crates/sonlo-core/src/languages.rs`, active non-quick language when selected, plus **更多语言…** opening Settings).
  - **App Actions Group**: Mocked **检查更新…** notice and **退出 Sonlo** (`⌘Q`) with safety teardown.
- **Settings** uses one reusable foreground window (820×600 pt, minimum 700×460 pt). A full-height sidebar selects one of three pages. The window title follows the selection.
  - **通用**: Global push-to-talk hotkey preset & keycap preview, searchable full BCP-47 language picker sheet (with native empty-search state), and idle HUD visibility toggle.
  - **音频**: Microphone authorization status/request/System Settings deep-link, physical microphone selection (preserving exact device names verbatim with loopback warning), speaker monitor toggle, output route & AEC capability, and `Sonlo Virtual Mic` readiness check with collapsible setup guide and Audio MIDI Setup launcher.
  - **模型** shows Gemini Live and Gemini Live Translate in separate rows. Both share one Google API key. Enable models here and choose **设为默认** or select a model in **翻译服务**. Both actions save the same default and restart an active session. Release push-to-talk before switching. Select another default before disabling the current one. Add or replace your own key in a separate secure window. A failed save keeps the draft for retry. Saving successfully, cancelling (Esc), or closing either window clears the draft. Sonlo never displays the stored key or writes it to preferences or logs.
- **Hybrid Adaptive Floating HUD**: Single reusable non-activating `NSPanel` that stays a slim single-row compact pill when idle (`<= 44pt`, optionally hidden when idle), expands dynamically (`<= 420pt` wide) to fit multi-line live bilingual captions and degraded-network warnings without clipping, lingers for 6 seconds post-turn, and preserves user-dragged bottom-center positioning.
- **Safety Lifecycle Hooks**: Automatically sends `{"cmd":"lock"}` and releases PTT on screen lock (`com.apple.screenIsLocked`), system sleep, fast user switch, and app quit.

## Helper JSON Lines Protocol

One `Process` per session (plus a short-lived process for device discovery), communicating over UTF-8 JSON lines on `stdin`/`stdout`:

- Device query: write `{"cmd":"devices"}\n`, close `stdin`, read `{"devices": FfiDeviceSnapshot}` (or `{"failure":"safe_code"}`).
- Session start: write `{"cmd":"start","api_key":"...","target_lang":"en","pipeline":"live-translate","input_device":null,"monitor_speakers":false}\n`.
  The optional `pipeline` field selects Gemini Live (`live-prompt`, also the default when omitted) or Gemini Live Translate (`live-translate`).
- Session control: `{"cmd":"down"}`, `{"cmd":"up"}`, `{"cmd":"lock"}`, `{"cmd":"stop"}`.
- Events: externally tagged `FfiAppEvent` JSON objects or `{"failure":"safe_code"}`. Partial UTF-8 chunks are buffered without loss, and stale events from superseded sessions or turns are ignored.

## Build, Test, and Package

Run unit & UI lifecycle tests (isolated from real Keychain, microphone, and permission prompts):

```bash
cd apps/macos
swift test --scratch-path ../../target/swift-macos
```

Build the release Swift executable:

```bash
cd apps/macos
swift build -c release --scratch-path ../../target/swift-macos
```

Build `sonlo-engine`, build the release Swift app, bundle `drivers/macos-blackhole/generated/device-manifest.json` into `Contents/Resources/device-manifest.json`, ad-hoc sign `apps/macos/dist/Sonlo.app`, and run the relocated packaged smoke check:

```bash
./apps/macos/build.sh
```

Run only the packaged smoke check against an existing bundle (verifying manifest equality, code signature, and relocated `devices` query):

```bash
./apps/macos/build.sh --smoke-only apps/macos/dist/Sonlo.app
```
