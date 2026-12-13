# Product design: Sonlo macOS UI and user flow redesign

- Status: Draft
- Mode: Builder
- Date: 2026-12-13

## Glossary

| Term | Definition |
| ---- | ---------- |
| Control center popover | The compact panel anchored to the macOS menu bar icon for daily session control and readiness checks. |
| Push-to-talk (PTT) | Global keyboard shortcut held while speaking to stream microphone audio for live translation, and released to mute. |
| Sonlo Virtual Mic | The virtual audio driver output device used by meeting apps (Zoom, Google Meet, Microsoft Teams) to receive translated speech. |
| Floating HUD | The non-activating floating panel that displays session state and live transcripts over active apps without taking keyboard focus. |

## Background

### Problem statement

When a Sonlo macOS user opens the app to set up or join a live multilingual meeting, the interface presents four sidebar tabs (`总览`, `音频与语言`, `接口与密钥`, `权限与设备`) built from hand-styled bordered cards, fixed-size text, and repeated status controls. Daily meeting actions live behind a plain text menu bar dropdown that truncates errors and hides hotkey and monitoring controls, while the floating HUD stays locked to a fixed `380x112` box that clutters the screen when idle and clips multi-line captions. First-time setup also diverges by entry point: starting from the menu bar redirects to the missing setup page, while starting from the overview card only flashes an error banner.

- **Evidence.** Direct inspection of the current macOS UI and model code at commit `bae68e9`. User reported that the current UI feels generic and sloppy and requested a full UI and user-flow review and redesign.
- **Constraints.**
  - macOS 14.0 minimum compatibility with zero third-party frameworks.
  - Quiet menu-bar-only launch must never open a window, request microphone permission, or capture audio at startup.
  - Local translation engine protocol, macOS Keychain-only API key storage, exact physical microphone name persistence, and automatic mute on screen lock or sleep remain unchanged.

### Value over alternatives

Compared with the current four-tab dashboard and text-only menu bar dropdown, separating daily meeting controls (menu bar popover and adaptive HUD) from infrequent configuration (a compact three-tab native Settings window) removes duplicate controls, shortens first-time setup to one guided path, and gives macOS users native system styling across Light and Dark appearances.

## Solution design

### Recommendation

Adopt the three-surface native macOS architecture:

1. Replace the text-only menu bar dropdown with a native menu bar Control Center popover for session start and stop, readiness guidance, language switching, speaker monitor toggling, and inline status alerts.
2. Replace the four-tab card dashboard window with a compact, single-column native macOS tabbed Settings window (`通用`, `音频`, `API 密钥`) using standard grouped forms and zero duplicated controls.
3. Replace the fixed `380x112` HUD box with a hybrid adaptive Floating HUD that shrinks to a slim single-row pill when idle (with an optional hide-when-idle toggle) and expands cleanly to fit live bilingual captions.

Tradeoff: using a menu bar popover in accessory mode adds focus and dismissal lifecycle rules compared with a plain dropdown menu, and existing menu bar UI tests must move to the new popover contract while keeping global app shortcuts (`⌘,`, `⌘W`, `⌘Q`) and Edit shortcuts intact.

### How it works

1. **Quiet launch.** The user launches Sonlo. The app shows only its menu bar waveform icon with no Dock icon, no open window, and no permission prompt (`F1`, `SC1`).
2. **First-time setup from the Control Center.** The user clicks the menu bar icon (`F1`). The popover refreshes permission status and device state without prompting, then displays a compact readiness checklist for any unmet prerequisite (microphone permission, Gemini API key, hotkey binding) plus a non-blocking audio output notice when neither `Sonlo Virtual Mic` nor speaker monitoring is active.
3. **Guided prerequisite resolution.** If the user clicks an incomplete checklist item or clicks **启动会话** while a prerequisite is missing, the popover closes and opens the reusable Settings window directly to the first missing tab (`音频` for microphone permission, `API 密钥` for API key, `通用` for hotkey) (`F1`, `F2`, `SC2`).
4. **Configuration in Settings.** In the tabbed Settings window (`F2`), the user grants microphone permission, selects a physical microphone or enables speaker monitoring, saves the Gemini API key in Keychain, and optionally searches the full language list or changes the PTT hotkey. Closing the window hides it and clears any unsaved API key draft (`F2`, `SC3`).
5. **Starting a session.** Once all three prerequisites pass, clicking **启动会话** in the Control Center starts the `sonlo-engine` session (`F1`). The menu bar icon reflects active status, and the Floating HUD enters its idle compact pill state (unless the user enabled hide-when-idle) (`F3`).
6. **Speaking and live captions.** While in a meeting app, the user holds the PTT hotkey. The Floating HUD expands without stealing focus to show live speaking status, original speech, and translated text sized to fit the text (`F3`, `SC4`). When the user releases the hotkey and the turn finishes, the caption remains readable for the hold window and then collapses back to the compact pill (or hides if hide-when-idle is enabled).
7. **Mid-session changes and recovery.** Switching target language in the Control Center while idle restarts the active session cleanly; switching while holding PTT is rejected with an inline notice (`F1`). Changing input microphone or speaker monitoring during an active session shows an inline **重启会话以生效** action (`F1`, `F2`). If the network degrades, both the Control Center and the Floating HUD display a warning until recovery (`F1`, `F3`). Screen lock, system sleep, user switch, or quitting stops and mutes the session immediately and hides the HUD (`F3`, `SC1`).

### Scope

- **Audience.** macOS users running Sonlo during live voice or video meetings.
- **Smallest usable outcome.** Complete visual and flow replacement of the macOS menu bar control, Settings window, and Floating HUD with passing unit, UI lifecycle, and packaged bundle smoke checks.
- **Included features.** `F1` (Menu Bar Control Center), `F2` (Compact Native Settings Window), `F3` (Hybrid Adaptive Floating HUD), `F4` (Native macOS Craft and Accessibility Guardrails).
- **Removals and mergers.**
  - Remove the standalone `总览` dashboard tab; move session controls and readiness checks into the Menu Bar Control Center (`F1`).
  - Merge `音频与语言` and `权限与设备` into `通用` (hotkey, full target language picker, HUD behavior) and `音频` (microphone permission, physical input mic, speaker monitor, virtual mic status and setup disclosure).
  - Remove custom bordered dashboard cards, hardcoded colors, fixed pixel font sizes, and the nested language scroll box.
- **Non-goals.**
  - No changes to Rust crates, the translation engine wire protocol, or virtual microphone driver packaging.
  - No custom free-form hotkey recorder beyond the existing preset list in this redesign.
  - No multi-turn transcript history persistence or export.
  - No Windows UI work.

### Assumptions and limits

- **Confirmed user decisions.**
  - Selected approach: Menu Bar Popover Control Center + compact native Settings window + hybrid adaptive Floating HUD.
  - Settings window navigation: classic macOS top tab bar with 3 non-overlapping tabs (`通用`, `音频`, `API 密钥`) and native grouped forms.
  - Floating HUD mode: hybrid adaptive (slim compact pill when idle with an optional hide-when-idle toggle; expands cleanly during speech and live captions).
- **Pending proposed defaults (blocking confirmation).**
  - `Proposed default (TBD): 6 seconds` post-turn caption linger duration before the Floating HUD collapses from `LiveCaption` back to `CompactPill` (or `Hidden` when hide-when-idle is enabled), chosen so users can finish reading the final translated sentence after releasing PTT without keeping a large caption box open indefinitely.
  - `Proposed default (TBD): false` for `hideHUDWhenIdle` (show the slim compact pill while a session is running and idle), chosen so first-time users retain a subtle visual reminder that their microphone session is armed and can opt into pure on-demand hiding with one toggle.
  - `Proposed default (TBD): single left-click popover interaction without a separate right-click menu`, keeping **设置…** and **退出 Sonlo** always visible in the popover footer alongside standard app menu shortcuts (`⌘,`, `⌘W`, `⌘Q`), chosen to avoid duplicating state across two menu bar entry surfaces.
- **Riskiest assumption and validation plan.** A menu bar popover hosted inside a menu-bar-only app must open reliably over active apps, dismiss cleanly on outside click or `Esc`, and never block standard `⌘,`, `⌘W`, `⌘Q`, or `⌘V` shortcuts when the Settings window is active. Validate with automated macOS UI lifecycle tests and live launch checks on macOS.

### Success criteria

| ID | Check window | Desired outcome and pass condition | Measurement context and method |
| -- | ------------ | ---------------------------------- | ------------------------------ |
| SC1 | Pre-ship | Quiet launch, safety teardown on screen lock, sleep, or quit, and existing engine and packaged bundle smoke checks pass with zero regressions. | Automated macOS test suite and packaged `.app` smoke check. |
| SC2 | Pre-ship | A user with missing microphone permission, missing API key, or unbound hotkey reaches the exact setup tab in 1 click from the Control Center without dead-end errors or automatic OS permission prompts. | Automated UI lifecycle tests covering all 3 prerequisite failure paths plus live launch verification. |
| SC3 | Pre-ship | Settings window contains exactly 3 tabs (`通用`, `音频`, `API 密钥`) with zero duplicated controls, single-window reuse, working Edit, App, and Window shortcuts, and draft secret clearing on close. | Automated UI lifecycle tests and visual inspection in Light and Dark appearances. |
| SC4 | Pre-ship | Floating HUD never steals focus, renders distinct `Hidden`, `CompactPill`, `LiveCaption`, and degraded-warning states, and resizes dynamically without clipping 2-line input and 3-line output transcripts. | Automated HUD state and visibility tests plus live visual layout check across short and long bilingual captions. |
| SC5 | Pre-ship | All macOS views pass native HIG, Light and Dark appearance, Dynamic Type, Reduce Motion, VoiceOver accessibility, and modern SwiftUI engineering review checks. | Independent review against project SwiftUI guidelines and live visual verification. |

## Requirements

### Feature 1: Menu Bar Control Center

#### User story

> To check readiness and control live translation during a meeting without opening a full window,
> as a macOS Sonlo user,
> I want to use a compact menu bar popover for session control, quick language switching, audio monitoring, and guided setup.

- **Related success criteria.** `SC1`, `SC2`, `SC5`
- **Boundaries and dependencies.** Requires quiet startup (menu bar only) and Settings tab routing. Interaction mode uses `Proposed default (TBD): single left-click popover interaction without a separate right-click menu`.

#### Rules

- **F1-AC1.** At app launch, Sonlo installs only the menu bar status item (`waveform` idle, `waveform.circle.fill` active, `waveform.badge.mic` live speaking) and opens zero windows, zero permission dialogs, and zero engine sessions.
- **F1-AC2.** Clicking the menu bar icon toggles the Control Center popover. Opening the popover refreshes microphone permission status (read-only) and triggers a non-blocking device snapshot query. Clicking outside the popover or pressing `Esc` closes it.
- **F1-AC3.** When one or more start prerequisites fail (`microphonePermission != .authorized`, `hasAPIKey == false`, or `hotkeyRegistered == false`), the popover displays an inline readiness checklist listing incomplete items. Clicking an item or clicking **启动会话** closes the popover and opens Settings directly to the first missing tab in priority order: `音频` (microphone permission), `API 密钥` (API key), `通用` (hotkey).
- **F1-AC4.** When all three prerequisites pass, clicking **启动会话** starts the translation session without opening Settings, and clicking **停止会话** stops the session cleanly.
- **F1-AC5.** When neither `Sonlo Virtual Mic` is ready nor `monitorSpeakers` is enabled (and device snapshot is loaded), the popover displays a non-blocking output guidance row with a one-click action to enable `扬声器监听` or open `音频` settings.
- **F1-AC6.** The popover displays the active target language with quick selection for `LanguageCatalog.quickMenuLanguages` and an entry to open full language selection in `通用` settings. Selecting a new language while `isPTTPressed == true` leaves `targetLanguage` unchanged and displays the hold-blocked error message; selecting while running and not holding PTT updates `targetLanguage` and restarts the session.
- **F1-AC7.** The popover exposes toggles for `扬声器监听` and `待机时隐藏悬浮窗`, plus current PTT hotkey keycaps. If `扬声器监听` or `selectedInputDeviceName` changes while `isSessionRunning == true`, the popover displays an inline **重启会话以生效** action that restarts the session in one click.
- **F1-AC8.** Errors, connection-degraded warnings, and notices wrap cleanly inside the popover with a dismiss button (never single-line menu truncation). The popover footer always exposes **设置…** (opens Settings and closes popover) and **退出 Sonlo** (sends safety stop or lock command and terminates).

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F1-E1: Quiet launch | F1-AC1 | Fresh app start with no API key and `.notDetermined` mic permission | `applicationDidFinishLaunching` finishes | Menu bar icon installed; Settings window is `nil`; microphone permission request count is `0`; active sessions count is `0`. |
| F1-E2: Start with missing mic permission | F1-AC3 | Popover open; `microphonePermission == .notDetermined`, `hasAPIKey == true` | User clicks **启动会话** | Popover closes; Settings window opens in foreground on `音频` tab; no session starts; OS mic dialog is not triggered automatically. |
| F1-E3: Start with missing API key | F1-AC3 | Popover open; `microphonePermission == .authorized`, `hasAPIKey == false`, `hotkeyRegistered == true` | User clicks **启动会话** | Popover closes; Settings window opens in foreground on `API 密钥` tab; no session starts. |
| F1-E4: Start with unbound hotkey | F1-AC3 | Popover open; mic authorized, API key saved, `hotkeyRegistered == false` | User clicks **启动会话** | Popover closes; Settings window opens in foreground on `通用` tab; no session starts. |
| F1-E5: Start when ready | F1-AC4 | Popover open; mic authorized, API key saved, hotkey registered | User clicks **启动会话** | Engine session starts; Settings window remains closed; popover shows active session state and **停止会话**. |
| F1-E6: Language change during PTT hold | F1-AC6 | Session running; `targetLanguage == "en"`; `isPTTPressed == true` | User picks `ja` in popover | `targetLanguage` stays `"en"`; session is not restarted; inline error notice states that language cannot change while holding PTT. |
| F1-E7: Speaker monitor toggle during active session | F1-AC7 | Session running; `monitorSpeakers == false` | User toggles `扬声器监听` on | `monitorSpeakers` persists as `true`; inline **重启会话以生效** action appears; clicking it restarts the session with `monitorSpeakers == true`. |
| F1-E8: Missing virtual mic advisory | F1-AC5 | Device snapshot loaded with `virtualMicReady == false` and `monitorSpeakers == false` | User opens popover | Non-blocking amber guidance row appears with actions to enable speaker monitor or open `音频` settings; **启动会话** remains clickable when the 3 prerequisites pass. |
| F1-E9: Footer quit safety | F1-AC8 | Session running with `isPTTPressed == true` | User clicks **退出 Sonlo** in popover footer | Safety teardown sends `lock` command to engine, unregisters hotkey, hides HUD, and invokes application termination. |

---

### Feature 2: Compact Native Settings Window

#### User story

> To configure shortcuts, languages, audio devices, permissions, and API credentials without hunting across duplicated dashboard cards,
> as a macOS Sonlo user,
> I want a compact, native three-tab Settings window with clear grouped controls.

- **Related success criteria.** `SC1`, `SC2`, `SC3`, `SC5`
- **Boundaries and dependencies.** Preserves single-window reuse, standard main menu shortcuts, Keychain-only secret handling, and verbatim physical mic name persistence.

#### Rules

- **F2-AC1.** Opening Settings from the Control Center, `⌘,`, or app reopen reuses one foreground window (ideal width `540pt`, minimum `500x440pt`) with a native macOS top tab bar containing exactly 3 tabs: `通用`, `音频`, and `API 密钥`. No fourth `总览` tab exists.
- **F2-AC2.** Opening or deminiaturizing the Settings window refreshes microphone permission status (read-only) and triggers a non-blocking device snapshot query. Closing the window hides it without releasing reuse and clears any unsaved API key draft.
- **F2-AC3.** The `通用` tab uses native grouped form rows for: (a) Push-to-talk hotkey preset selection with keycap preview and conflict warning when the hotkey is unbound; (b) Target language display and button opening a searchable full-language picker sheet across all supported languages (matching code, English name, and Chinese name, displaying a native empty-search state when 0 results match, with zero nested scroll views); and (c) `待机时隐藏悬浮窗` toggle (`Proposed default (TBD): false`).
- **F2-AC4.** The `音频` tab uses native grouped form rows for: (a) Microphone permission status with **请求权限** (only when not yet determined), **打开系统设置** (when denied or restricted), and refresh button; (b) Input microphone picker (`跟随系统默认麦克风`, all physical mics with exact name preservation, offline label for missing saved device) plus loopback warning when the system default input is a virtual device; (c) `扬声器监听` toggle plus current output route and echo cancellation status; (d) inline **重启会话以生效** prompt when input mic or speaker monitor changed during a running session; and (e) `Sonlo Virtual Mic` status, refresh check, **打开音频 MIDI 设置**, and a collapsible setup guide disclosure shown when virtual mic is not ready.
- **F2-AC5.** The `API 密钥` tab uses native grouped form rows for Keychain storage status (never displaying stored secret content), a secure input field for entering or replacing the key, **保存到钥匙串** (disabled when trimmed draft is empty; clears draft on success), **删除已存密钥** (destructive action, disabled when no key is saved), and a concise privacy and billing note.
- **F2-AC6.** Standard Edit shortcuts (`⌘Z`, `⇧⌘Z`, `⌘X`, `⌘C`, `⌘V`, `⌘A`), App shortcuts (`⌘,`, `⌘Q`), and Window shortcuts (`⌘W`, `⌘M`) work via the app main menu and active text field responder in all text and secure inputs.

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F2-E1: Single window reuse across tabs | F2-AC1, F2-AC2 | Settings closed | Open Settings on `API 密钥`, then open on `音频`, close window, reopen on `通用` | Same `NSWindow` instance reused all 3 times; tab updates to match each request; `draftAPIKey` cleared on close. |
| F2-E2: Full language search match and empty state | F2-AC3 | User opens language picker sheet from `通用` | User types `"ja"` then types `"zzzzzz"` | `"ja"` filters to Japanese entries without nested scroll containers; `"zzzzzz"` shows native empty-search state (`ContentUnavailableView`). |
| F2-E3: Exact physical mic name preserved | F2-AC4 | Device list contains `"  USB Mic  "` | User selects `"  USB Mic  "` and restarts app | Saved and reloaded `selectedInputDeviceName` equals `"  USB Mic  "` verbatim without trimming. |
| F2-E4: API key blank rejection | F2-AC5 | `API 密钥` tab open; `draftAPIKey == "   "` | User inspects **保存到钥匙串** button | Button is disabled; Keychain state remains unchanged. |
| F2-E5: API key save and draft wipe | F2-AC5 | `API 密钥` tab open; `draftAPIKey == "AIza-demo-key"` | User clicks **保存到钥匙串** | Key saved to Keychain; `hasAPIKey == true`; `draftAPIKey` immediately cleared to `""`; secret text never shown on screen. |
| F2-E6: Main menu paste in SecureField | F2-AC6 | Settings window key; `SecureField` is First Responder | User presses `⌘V` and `⌘A` | First Responder handles paste and select-all cleanly through app main menu actions. |

---

### Feature 3: Hybrid Adaptive Floating HUD

#### User story

> To see whether translation is active and read live bilingual captions without blocking my meeting window or losing keyboard focus,
> as a macOS Sonlo user,
> I want a floating HUD that stays minimal when idle and expands automatically to fit live captions.

- **Related success criteria.** `SC1`, `SC4`, `SC5`
- **Boundaries and dependencies.** Uses a single reusable non-activating `NSPanel`. Idle visibility default uses `Proposed default (TBD): false` for `hideHUDWhenIdle`; caption linger uses `Proposed default (TBD): 6 seconds`.

#### Rules

- **F3-AC1.** The HUD uses a single reusable non-activating `NSPanel` (`canBecomeKey == false`, `canBecomeMain == false`, `.nonactivatingPanel`, `.floating` level, visible across Spaces and full-screen auxiliary windows, draggable by background).
- **F3-AC2.** HUD presentation follows the four-state model below (`Hidden`, `CompactPill`, `LiveCaption`, and degraded-warning visibility override).
- **F3-AC3.** In `CompactPill` state, the HUD renders a single compact row (status dot, short status or hotkey cap, and target language badge) sized to its intrinsic content height (`<= 44pt`) and bottom-centered above the screen visible frame unless dragged by the user.
- **F3-AC4.** In `LiveCaption` state, the HUD dynamically resizes its panel height to fit wrapped original speech (up to 2 lines) and translated output (up to 3 lines) plus optional degraded warning without clipping any visible line. Panel width stays bounded (`<= 420pt`).
- **F3-AC5.** After a turn completes and the session returns to `ready` or `passthroughIdle` (`isPTTPressed == false`), the HUD keeps the latest caption visible for `Proposed default (TBD): 6 seconds`, then transitions to `CompactPill` (when `hideHUDWhenIdle == false`) or `Hidden` (when `hideHUDWhenIdle == true` and no degraded warning is active). Starting a new PTT press cancels any pending collapse timer immediately.
- **F3-AC6.** Whenever `connectionDegradedMessage` is non-empty during an active session, the HUD remains visible (overriding `hideHUDWhenIdle == true`) and shows the compact amber warning line until `connectionDegradedMessage` clears or the session stops.
- **F3-AC7.** When macOS Reduce Motion is enabled, state transitions avoid spring or slide motion and use subtle crossfade or immediate frame updates.

#### State transition table

| Current state | Trigger event | Guard condition | Next state | Observable HUD outcome |
| ------------- | ------------- | --------------- | ---------- | ---------------------- |
| `Hidden` | Session starts (`connecting`, `ready`, or `passthroughIdle`) | `hideHUDWhenIdle == false` | `CompactPill` | Panel appears at bottom center as a slim single-row pill without stealing focus. |
| `Hidden` | Session starts (`connecting`, `ready`, or `passthroughIdle`) | `hideHUDWhenIdle == true` and no degraded warning | `Hidden` | Panel stays hidden while armed idle. |
| `Hidden` or `CompactPill` | State enters `translating`, `tail`, or `passthroughLive`, or non-empty transcript arrives | `isSessionRunning == true` | `LiveCaption` | Panel expands smoothly to fit status header and live transcript lines without clipping. |
| `Hidden` | `connectionDegradedMessage` becomes non-empty | `isSessionRunning == true` | `CompactPill` (with warning row) | Panel appears despite `hideHUDWhenIdle == true` so the user sees the degraded network warning. |
| `LiveCaption` | Turn ends and state returns to `ready` or `passthroughIdle` | `isPTTPressed == false` | `LiveCaption` (linger timer starts) | Caption stays readable for `Proposed default (TBD): 6 seconds`. |
| `LiveCaption` (lingering) | Linger timer expires | `isPTTPressed == false`, `hideHUDWhenIdle == false` | `CompactPill` | Panel shrinks smoothly back to the single-row compact pill. |
| `LiveCaption` (lingering) | Linger timer expires | `isPTTPressed == false`, `hideHUDWhenIdle == true`, no degraded warning | `Hidden` | Panel orders out cleanly until the next PTT hold or warning. |
| `LiveCaption` (lingering) | User presses PTT again (`translating`) | `isSessionRunning == true` | `LiveCaption` | Linger timer cancels; HUD stays expanded for the new turn. |
| Any active state | Session stops or safety event (`screenLocked`, `systemSleep`, `userSessionResigned`, `appWillTerminate`) | Any | `Hidden` | Linger timer cancels; panel immediately hides (`orderOut`). |

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F3-E1: Idle pill default | F3-AC1, F3-AC3 | Session starts and reaches `ready`; `hideHUDWhenIdle == false`; no transcript | `syncVisibility()` runs | Non-activating panel appears once in `CompactPill` layout (`<= 44pt` tall) and does not become key window. |
| F3-E2: Idle hidden opt-in | F3-AC2 | Session reaches `ready`; `hideHUDWhenIdle == true`; no degraded warning | `syncVisibility()` runs | Panel remains hidden (`isVisible == false`). |
| F3-E3: Expand for long bilingual caption | F3-AC4 | Session active in `translating`; 2-line Chinese input + 3-line English output + degraded message | Transcript updates | Panel enters `LiveCaption` and grows height dynamically so all visible lines and the warning row fit without clipping. |
| F3-E4: Post-turn collapse | F3-AC5 | `LiveCaption` with completed turn; state returns to `ready`; `hideHUDWhenIdle == false` | `Proposed default (TBD): 6 seconds` elapse with no new PTT press | Panel collapses to `CompactPill`. |
| F3-E5: Degraded warning overrides hidden idle | F3-AC6 | Session in `ready`; `hideHUDWhenIdle == true`; HUD currently `Hidden` | `connectionStatus(degraded: true, ...)` arrives | HUD becomes visible with amber warning row; when `degraded: false` arrives, HUD returns to `Hidden`. |
| F3-E6: Screen lock hides HUD immediately | F3-AC2 | HUD visible in `LiveCaption` | `screenLocked` safety event triggers | PTT releases, engine receives `lock`, session resets to `disconnected`, and HUD hides immediately. |

---

### Feature 4: Native macOS Craft and Accessibility Guardrails

#### User story

> To have Sonlo look and behave like a first-party macOS utility in Light Mode, Dark Mode, larger text sizes, and VoiceOver,
> as a macOS Sonlo user,
> I want native system typography, semantic colors, accessible controls, and unobstructed window chrome.

- **Related success criteria.** `SC3`, `SC5`
- **Boundaries and dependencies.** Applies to the Control Center popover, Settings window, and Floating HUD on macOS 14.0 and newer.

#### Rules

- **F4-AC1.** All surfaces adapt automatically to macOS Light Mode, Dark Mode, and Increased Contrast using system materials, system semantic colors, and Dynamic Type text scaling rather than hardcoded RGB palettes or fixed pixel font sizes.
- **F4-AC2.** Every icon-only control (refresh, dismiss alert, clear search) exposes a descriptive Chinese accessibility label for VoiceOver, and every picker or toggle inside Settings exposes a clear visible and accessible label.
- **F4-AC3.** Empty search states in the full language picker display a clear native empty-state message including the unmatched query.
- **F4-AC4.** Window titlebar and toolbar spacing respects standard macOS safe areas so no content overlaps window traffic-light controls at any supported window size (`>= 500x440pt`).

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F4-E1: VoiceOver on icon actions | F4-AC2 | User focuses the device refresh button or banner dismiss button with VoiceOver | VoiceOver reads the control | Control announces its descriptive Chinese action title rather than a raw symbol name or unlabeled button. |
| F4-E2: Light and Dark contrast | F4-AC1 | User switches macOS between Light Mode and Dark Mode | Settings window, Control Center popover, and Floating HUD render | Surfaces adapt automatically using system materials and semantic foreground styles with readable contrast and zero hardcoded light-only or dark-only fills. |
| F4-E3: Empty language search presentation | F4-AC3 | User opens the full language picker sheet | User enters `"zzzzzz"` | Picker displays a native empty-state view explaining no languages match `"zzzzzz"`. |
| F4-E4: Window chrome clearance | F4-AC4 | Settings window opens at default (`540pt`) and minimum (`500x440pt`) sizes | Top tab bar and form content render | Native macOS window chrome separates traffic lights from content with zero overlap. |
