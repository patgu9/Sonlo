# Sonlo macOS Native App (`apps/macos/`)

GPL-3.0-only native macOS menu bar app built with **SwiftPM + SwiftUI + AppKit** (`LSUIElement = true`), coordinating with the local `sonlo-engine` helper binary over UTF-8 JSON lines.

## Highlights

- **Quiet Menu Bar Launch**: Starts in `.accessory` (`LSUIElement`) mode with a template waveform status icon (`waveform` idle, `waveform.circle.fill` active, `waveform.badge.mic` live speaking), no Dock icon, and no automatic microphone permission prompts or audio capture on startup.
- **Native Menu Bar Dropdown (`NSMenu`)** uses three groups with native section headers and template SF Symbols. The status icon tooltip shows the session status and target language.
  - **Session** starts with `Sonlo · <状态>` and **启动翻译会话** or **停止翻译会话**. When needed, the menu offers **重启会话以生效**, setup links to **音频**, **模型**, or **通用**, and brief alerts.
  - **翻译配置** shows `翻译至<语言> >`, `翻译服务：<模型> >`, and `麦克风：<设备> >`. The language submenu lists 13 quick choices, the current language if outside that list, and **更多语言…**. The service submenu marks the default model and links to **管理模型…**. The microphone submenu preserves exact device names, marks default and offline devices, and offers **刷新设备列表**.
  - **App actions** include **打开 Sonlo…** (`⌘,`), **检查更新…** (mock notice), and **退出 Sonlo** (`⌘Q`) with safety teardown.
- **Settings** uses one reusable foreground window (820×600 pt, minimum 700×460 pt). A full-height sidebar selects one of four pages. The window title follows the selection.
  - **通用** lets you record a push-to-talk shortcut inline and checks for conflicts. The default is `Fn` alone. Sonlo checks Accessibility permission silently. If permission is missing, a hint and an alert link to System Settings. Sonlo checks again when you return. You can also search the full BCP-47 language list in a sheet with a native empty-search state and choose whether to show the HUD when idle.
  - **音频**: Microphone authorization status/request/System Settings deep-link, physical microphone selection (preserving exact device names verbatim with loopback warning), speaker monitor toggle, output route & AEC capability, and `Sonlo Virtual Mic` readiness check with collapsible setup guide and Audio MIDI Setup launcher.
  - **模型** shows Gemini Live and Gemini Live Translate in separate rows. Both share one Google API key. Enable models here and choose **设为默认** or select a model in **翻译服务**. The picker on **音色选择** uses the same enabled models. Changing the default from any of these three places restarts an active session once. Release push-to-talk before switching. Select another default before disabling the current one. Use the shared **Google API 密钥** row to add, replace or delete the key. Adding the first key here enables Gemini Live. Enabling a model without a key opens the secure editor for that model. Replacing the key preserves the enabled models and default. A failed save keeps the draft for retry. Saving successfully, cancelling (Esc), or closing either window clears the draft. Sonlo never displays the stored key or writes it to preferences or logs.
  - **音色选择** loads the Google voice list only when this page is open and a model and key are configured. Both Gemini models share a choice. Select a name to pin it below **默认音色**. The choice takes effect next session. Select **默认音色** to use each model’s own default, even offline. On first launch after upgrade, Sonlo imports only the previously selected model’s valid voice. It keeps the old records and never imports them again after reset.
  - **试听** downloads a public sample without a key or microphone audio. A sample can sound different from live speech. Preview leaves the choice and scroll position unchanged. Selecting a voice, switching models, leaving the page, closing Settings or pressing push-to-talk stops preview.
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
