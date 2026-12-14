# Sonlo macOS Native App (`apps/macos/`)

GPL-3.0-only native macOS menu bar app built with **SwiftPM + SwiftUI + AppKit** (`LSUIElement = true`), coordinating with the local `sonlo-engine` helper binary over UTF-8 JSON lines.

## Meeting prompt integration

**通用 → 会议开始时提示开启翻译** defaults to off. When enabled, Sonlo checks local audio activity flags for Zoom and Teams every two seconds. Ten seconds of simultaneous input and output in the same process can trigger a prompt. This check does not read audio or prove that you joined a meeting. An extended microphone test can trigger a prompt, and clients that use separate audio processes may go undetected.

Only **开启翻译** checks setup and starts translation. Leaving dismisses the prompt and keeps any running session. Turning the setting off stops observation. Meeting language and voice preferences apply when you select the app for the next session.

## When the connection fails

Sonlo mutes the virtual microphone by default. To allow untranslated speech during an outage, stop the session and turn on **音频 → 断线后允许原声直通**. You must release the shortcut and press it again before anyone can hear your voice.

**模型 → 备用模型** is off by default. If enabled, Sonlo can try another enabled model once after a temporary failure during initial setup. Both models use the same key and voice. The second attempt can incur charges. Sonlo does not repeat a spoken turn on the backup model.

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
- **Safety Lifecycle Hooks**: Automatically sends `{"id":4,"req":{"cmd":"lock"}}` and releases PTT on screen lock (`com.apple.screenIsLocked`), system sleep, fast user switch, and app quit.

## Microphone selection

The menu and Audio settings share one selection. First launch follows the system default. Pinning requires a unique, nonblank macOS HAL UID with `uid_reliable: true`. A short device code distinguishes identical names across list reordering. A rename updates the label. Changing the UID or switching to the system default requires a session restart. Release PTT before switching.

A saved name migrates only when exactly one physical input has that exact name and a reliable UID. Multiple matches require a manual choice, even after relaunch. An unresolved or disconnected choice blocks startup. Reconnect and refresh, or explicitly choose the system default. Neither mode substitutes the first input. Fixed capture checks the bound device ID and UID on VoiceProcessingIO and on input-only AUHAL, including permitted AEC fallback.

## Helper JSON Lines Protocol

One `Process` per session (plus a short-lived process for device discovery), communicating over UTF-8 JSON lines on `stdin`/`stdout`:

1. Send `{"id":1,"req":{"cmd":"hello","version":1}}` on each launch. Wait up to 3 seconds for
   `{"id":1,"reply":{"hello":{"version":1,"capabilities":["devices","session","pipeline:live-prompt","pipeline:live-translate","voice_name"]}}}`.
   Ignore extra capabilities. Reject incompatible helpers without fallback or automatic restart.
2. For discovery require `devices`, then send `{"id":2,"req":{"cmd":"devices"}}`.
   The matching `reply.devices` contains the original device snapshot. Return it without waiting for exit.
3. For translation require `session` and the selected pipeline capability. An omitted pipeline uses
   `live-prompt`. An explicit voice also requires `voice_name`. Only then send
   `{"id":2,"req":{"cmd":"start","api_key":"...","target_lang":"en","pipeline":"live-translate","voice_name":"Novel","input_device":null,"input_device_uid":null,"monitor_speakers":false}}`.
   For a pinned microphone, set `input_device_uid` to the exact UID and leave `input_device` null.
   The helper rejects blank UIDs and requests containing both a UID and a legacy name.
   Never send raw audio. `{"id":2,"reply":{"started":{}}}` confirms local acceptance.
   Cloud readiness arrives separately as an externally tagged `SessionReady` event without an ID.
4. Give each command a new increasing positive ID. For example, `{"id":3,"req":{"cmd":"down"}}`
   receives `{"id":3,"reply":{"ok":{}}}`. Send `up`, `lock` or `stop` without waiting for prior acknowledgements.
   During launch only a still-held shortcut triggers capture. Lock or stop cancels negotiation.
   Close stdin after shutdown. Allow 2 seconds for a lock and 3 seconds for a stop, or 1 second for a stop while the start reply is pending.

Each local request after hello has a 10-second deadline. Ignore unknown and completed IDs.
A matching `reply.failure` contains a safe code. Malformed frames or premature EOF end the attempt.
The helper limits input lines to 64 KiB. Swift limits lines and queued early events to 1 MiB each,
with a maximum of 256 queued events. See the [shared examples](../../tests/fixtures/engine-ipc/v1.json).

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
