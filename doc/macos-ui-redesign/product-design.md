# Product design: Sonlo macOS UI and user flow redesign

- Status: Agreed
- Mode: Builder
- Date: 2026-12-13

## Glossary

| Term | Definition |
| ---- | ---------- |
| Native menu bar dropdown | The lightweight AppKit `NSMenu` attached to the macOS status item for daily session start/stop, input microphone switching, target language switching, and app entry. |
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

Compared with the earlier four-page dashboard or a dense custom popover card, pairing a minimalist native macOS menu bar dropdown (exposing only daily meeting controls and device, language and translation submenus) with a compact three-page native Settings window and adaptive Floating HUD removes duplicate controls, eliminates custom popover focus quirks, shortens first-time setup to one guided path, and gives macOS users native system styling across Light and Dark appearances.

## Solution design

### Recommendation

Adopt the three-surface native macOS architecture:

1. Use a minimalist native macOS `NSMenu` dropdown (`NSStatusItem.menu`) with native macOS 14 section headers, SF Symbols, and a 3-group action-first structure: live session status & start/stop toggle (plus conditional attention items), active translation configuration (`翻译至<语言>` `>`, `翻译服务：<模型>` `>`, `麦克风：<设备>` `>`), and app actions (`打开 Sonlo… ⌘,`, `检查更新…` mocked placeholder in v1, `退出 Sonlo ⌘Q`).
2. Keep the native macOS sidebar Settings window (`通用`, `音频`, `模型`) using standard grouped forms for all infrequent configuration, switches (`扬声器监听`, `待机时隐藏悬浮窗`), full language search, virtual mic setup, and Keychain API key management.
3. Keep the hybrid adaptive Floating HUD that shrinks to a slim single-row pill when idle (with an optional hide-when-idle toggle in Settings) and expands cleanly to fit live bilingual captions.

Tradeoff: moving from a custom `NSPopover` to a native `NSMenu` removes inline toggles and multi-line cards from the menu bar, trading in-place switch density for native macOS appearance, zero focus/dismissal lifecycle bugs, and direct input-microphone switching via native cascading submenus.

### How it works

1. **Quiet launch.** The user launches Sonlo. The app shows only its menu bar waveform icon with no Dock icon, no open window, and no permission prompt (`F1`, `SC1`).
2. **Opening the menu bar dropdown.** The user clicks the menu bar icon (`F1`). AppKit populates the native 3-group dropdown menu in `menuNeedsUpdate(_:)` (refreshing microphone permission read-only and triggering a non-blocking device snapshot query) without modifying menu structure inside `menuWillOpen(_:)` or `menuDidClose(_:)`.
3. **Guided prerequisite resolution.** If any prerequisite is missing (microphone permission, Gemini API key, hotkey binding), the menu shows concise actionable setup items below the session action. Clicking a setup item or clicking **启动翻译会话** while a prerequisite is missing opens the reusable Settings window directly to the matching page (`音频` for microphone permission, `模型` for API key, `通用` for hotkey; priority order `音频` → `模型` → `通用`) (`F1`, `F2`, `SC2`).
4. **Configuration in Settings.** In the sidebar Settings window (`F2`), the user grants microphone permission, selects a physical microphone or enables speaker monitoring, saves the Gemini API key in Keychain, and optionally searches the full language list, toggles hide-when-idle, or changes the PTT hotkey. Closing the window hides it and clears any unsaved API key draft (`F2`, `SC3`).
5. **Starting a session.** Once all three prerequisites pass, clicking **启动翻译会话** starts the `sonlo-engine` session without opening Settings (`F1`). The menu bar icon reflects active status, and the Floating HUD enters its idle compact pill state (unless the user enabled hide-when-idle) (`F3`).
6. **Speaking and live captions.** While in a meeting app, the user holds the PTT hotkey. The Floating HUD expands without stealing focus to show live speaking status, original speech, and translated text sized to fit the text (`F3`, `SC4`). When the user releases the hotkey and the turn finishes, the caption remains readable for the hold window and then collapses back to the compact pill (or hides if hide-when-idle is enabled).
7. **Mid-session changes and recovery.** Switching target language from the menu bar language submenu while idle restarts the active session cleanly; switching while holding PTT is rejected with a notice (`F1`). Switching input microphone from the menu bar microphone submenu (or toggling speaker monitoring in Settings) during an active session surfaces an actionable **重启会话以生效** menu item (`F1`, `F2`). If the network degrades, the Floating HUD displays a warning and the menu surfaces a concise alert item routing to Settings (`F1`, `F3`). Screen lock, system sleep, user switch, or quitting (`⌘Q`) stops and mutes the session immediately and hides the HUD (`F1`, `F3`, `SC1`).

### Scope

- **Audience.** macOS users running Sonlo during live voice or video meetings.
- **Smallest usable outcome.** Native 3-group macOS menu bar dropdown (`NSMenu`), compact three-page Settings window, and hybrid adaptive Floating HUD with passing unit, UI lifecycle, and packaged bundle smoke checks.
- **Included features.** `F1` (Native macOS Menu Bar Dropdown), `F2` (Compact Native Settings Window), `F3` (Hybrid Adaptive Floating HUD), `F4` (Native macOS Craft and Accessibility Guardrails).
- **Removals and mergers.**
  - Remove the standalone `总览` dashboard page; keep session start/stop and readiness routing in the Menu Bar (`F1`).
  - Remove the custom `NSPopover` Control Center UI (`MenuBarPopoverView`, `PopoverHostingController`, `ReadinessChecklistView`, `AudioOutputAdvisoryView`) in favor of native `NSMenu`.
  - Removed IDs (never reused): `F1-AC5`, `F1-AC7`, `F1-AC8`, `F1-E7`, `F1-E8` (popover-only advisory card, menu bar switches/keycaps, and popover banner/footer layout). Both `扬声器监听` and `待机时隐藏悬浮窗` remain exclusively in Settings (`F2`).
  - Merge `音频与语言` and `权限与设备` into `通用` (hotkey, full target language picker, HUD behavior) and `音频` (microphone permission, physical input mic, speaker monitor, virtual mic status and setup disclosure).
  - Remove custom bordered dashboard cards, hardcoded colors, fixed pixel font sizes, and the nested language scroll box.
- **Non-goals.**
  - No changes to Rust crates, the translation engine wire protocol, or virtual microphone driver packaging.
  - No real auto-updater framework or network update check in v1 (`检查更新…` uses a local mocked confirmation handler).
  - No new shortcut types or changes to microphone access.
  - No multi-turn transcript history persistence or export.
  - No Windows UI work.

### Assumptions and limits

- **Confirmed user decisions.**
  - Menu bar UI form factor: native macOS `NSMenu` dropdown (`NSStatusItem.menu`) aligned with Superwhisper's clean 3-group menu layout, keeping the three-page Settings window (`F2`) and hybrid adaptive Floating HUD (`F3`).
  - Minimalist menu bar exposure: expose live session status header, **启动/停止翻译会话** (plus conditional attention/restart items when abnormal), **翻译至<语言> (`>`)**, **翻译服务：<模型|未配置> (`>`)**, **麦克风：<设备|跟随系统默认> (`>`)**, **打开 Sonlo… (`⌘,`)**, **检查更新…** (mocked), and **退出 Sonlo (`⌘Q`)**. Exclude `扬声器监听`, `待机时隐藏悬浮窗`, hotkey keycaps, live transcript preview, and version number row from the menu bar.
  - Edit the shortcut in one row. Check Fn access on entry to **通用**. Only **去授权** requests access.
  - Settings window navigation: full-height sidebar with three pages (`通用`, `音频`, `模型`) and native grouped forms.
  - Floating HUD mode: hybrid adaptive (slim compact pill when idle with an optional hide-when-idle toggle; expands cleanly during speech and live captions).
  - Post-turn caption linger duration: `6 seconds` after returning to idle before collapsing from `LiveCaption` to `CompactPill` (or `Hidden` when hide-when-idle is enabled).
  - Default `hideHUDWhenIdle`: `false` (show the slim compact pill while a session is running and idle; user can opt into hiding with one toggle in Settings).
- **Riskiest assumption and validation plan.** Updating the input microphone submenu after an asynchronous `menuWillOpen(_:)` device query must keep the open `NSMenu` stable without dropping submenu tracking or altering exact verbatim physical mic names. Validate with automated macOS UI lifecycle tests and live launch inspection on macOS.

### Success criteria

| ID | Check window | Desired outcome and pass condition | Measurement context and method |
| -- | ------------ | ---------------------------------- | ------------------------------ |
| SC1 | Pre-ship | Quiet launch, safety teardown on screen lock, sleep, or quit, and existing engine and packaged bundle smoke checks pass with zero regressions. | Automated macOS test suite and packaged `.app` smoke check. |
| SC2 | Pre-ship | A user with missing microphone permission, missing API key, or unbound hotkey reaches the exact setup page in 1 click from the Menu Bar without dead-end errors or automatic OS permission prompts. | Automated UI lifecycle tests covering all 3 prerequisite failure paths plus live launch verification. |
| SC3 | Pre-ship | Settings window contains exactly 3 pages (`通用`, `音频`, `模型`) with zero duplicated controls, single-window reuse, working Edit, App, and Window shortcuts, and draft secret clearing on close. | Automated UI lifecycle tests and visual inspection in Light and Dark appearances. |
| SC4 | Pre-ship | Floating HUD never steals focus, renders distinct `Hidden`, `CompactPill`, `LiveCaption`, and degraded-warning states, and resizes dynamically without clipping 2-line input and 3-line output transcripts. | Automated HUD state and visibility tests plus live visual layout check across short and long bilingual captions. |
| SC5 | Pre-ship | All macOS surfaces pass native HIG, Light and Dark appearance, Dynamic Type, Reduce Motion, VoiceOver accessibility, and modern SwiftUI engineering review checks. | Independent review against project SwiftUI guidelines and live visual verification. |
| SC6 | Pre-ship | A valid shortcut takes one click and one key sequence. Canceling or trying an unauthorized Fn leaves the saved shortcut and active session intact. | Test with and without access, then check focus changes and the return from System Settings on macOS. |

## Requirements

### Feature 1: Native macOS Menu Bar Dropdown

#### User story

> To start or stop live translation and switch input microphone or target language quickly during a meeting without visual clutter,
> as a macOS Sonlo user,
> I want a minimalist native macOS menu bar dropdown with cascading device, language and translation submenus.

- **Related success criteria.** `SC1`, `SC2`, `SC5`
- **Boundaries and dependencies.** Requires quiet startup (menu bar only), Settings page routing, and exact physical microphone name preservation. Uses native `NSStatusItem.menu` (`NSMenu`) with `NSMenuDelegate`.

#### Rules

- **F1-AC1.** At app launch, Sonlo installs only the menu bar status item (`waveform` idle, `waveform.circle.fill` active, `waveform.badge.mic` live speaking) with its attached `NSMenu` and opens zero windows, zero permission dialogs, and zero engine sessions.
- **F1-AC2.** Before the menu opens, `menuNeedsUpdate(_:)` refreshes microphone permission status (read-only), rebuilds menu items to reflect current state, and triggers a non-blocking device snapshot query. `menuWillOpen(_:)` and `menuDidClose(_:)` track menu open state without mutating menu structure synchronously inside those callbacks (any deferred structural rebuild runs after tracking ends). AppKit handles native menu highlight, `Esc` dismissal, outside-click dismissal, and submenu navigation without stealing focus from other apps.
- **F1-AC3.** When one or more start prerequisites fail (`microphonePermission != .authorized`, `hasAPIKey == false`, or `hotkeyRegistered == false`), Group 1 displays concise actionable setup items below the session action (one per missing prerequisite). Clicking a setup item opens Settings directly to that item's page (`音频` for microphone permission, `模型` for API key, `通用` for hotkey). Clicking **启动翻译会话** while any prerequisite is missing opens Settings directly to the first missing page in priority order: `音频`, then `模型`, then `通用`, without prompting OS microphone permission.
- **F1-AC4.** When all three prerequisites pass, clicking **启动翻译会话** starts the translation session without opening Settings, and clicking **停止翻译会话** stops the session cleanly.
- **F1-AC6.** Group 2 includes a cascading **目标语言** submenu (`>`) whose root title displays `翻译至\(LanguageCatalog.shortDisplayName(for: model.targetLanguage))` (for example, `翻译至英语`, `翻译至简体中文`, `翻译至日语`, never bare `en` for known languages) and updates in place while the menu is open without disturbing submenu item identity on unrelated state changes. The submenu lists `LanguageCatalog.quickMenuLanguages` (using `menuDisplayTitle` such as `英语 (en)` and marking the active language with `.on`), includes the current language if it falls outside the quick list, followed by a separator and **更多语言…** (opens Settings `通用`). Selecting a new language while `isPTTPressed == true` leaves `targetLanguage` unchanged and sets the hold-blocked error message; selecting while running and not holding PTT updates `targetLanguage` and restarts the session.
- **F1-AC9.** Group 2 includes a cascading **输入麦克风** submenu (`>`) whose root title displays `麦克风：<activeDevice>`, where `<activeDevice>` is the selected physical microphone name verbatim (appending `（离线）` when absent from the loaded snapshot), or `<defaultMicName>（默认）` when following system default and a default physical mic is known, or `跟随系统默认` before a snapshot loads. The submenu lists `跟随系统默认麦克风`, all detected physical microphones (exact verbatim names preserved, default tagged `（默认）`, active selection marked `.on`), an offline item if a saved device is unplugged, a separator, and **刷新设备列表**. Selecting a device updates `selectedInputDeviceName` and persists it; if a session is running and audio config now differs (`needsSessionRestartForAudioChange == true`), Group 1 exposes an actionable **重启会话以生效** item.
- **F1-AC10.** The native menu follows a 3-group action-first layout with native macOS 14 section headers, template SF Symbols, and separators:
  - Group 1 (Session & Status): native status section header (`Sonlo · 待完成配置` when stopped with missing prerequisites, `Sonlo · 未启动` when stopped and ready, or `Sonlo · <statusLabel>` when running), **启动翻译会话** / **停止翻译会话**, plus conditional attention items only when needed (**重启会话以生效**, missing prerequisite items, or a concise clickable error/degraded notice opening Settings). The status bar button tooltip mirrors `<statusHeader> · <languageRootTitle>`.
  - Group 2 (Configuration): native `翻译配置` section header followed by **翻译至<语言>** (`>`), **翻译服务：<默认模型|未配置>** (`>`), and **麦克风：<当前设备>** (`>`) submenus. **翻译服务** lists enabled models, checks the default, updates its root title in place while open, and opens **模型** through **管理模型…**. The menu omits `扬声器监听`, `待机时隐藏悬浮窗`, hotkey keycaps, and live transcript previews.
  - Group 3 (App): **打开 Sonlo…** (`⌘,`, opens reusable Settings window), **检查更新…** (invokes a mocked update-check handler presenting a non-destructive up-to-date notice, with no version label row), and **退出 Sonlo** (`⌘Q`, runs synchronous safety teardown `.appWillTerminate` before terminating).

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F1-E1: Quiet launch | F1-AC1 | Fresh app start with no API key and `.notDetermined` mic permission | `applicationDidFinishLaunching` finishes | Menu bar icon and `NSMenu` installed; Settings window is `nil`; microphone permission request count is `0`; active sessions count is `0`. |
| F1-E2: Start with missing mic permission | F1-AC3 | `microphonePermission == .notDetermined`, `hasAPIKey == true` | User triggers **启动翻译会话** | Settings window opens in foreground on `音频` page; no session starts; OS mic dialog is not triggered automatically. |
| F1-E3: Start with missing API key | F1-AC3 | `microphonePermission == .authorized`, `hasAPIKey == false`, `hotkeyRegistered == true` | User triggers **启动翻译会话** | Settings window opens in foreground on `模型` page; no session starts. |
| F1-E4: Start with unbound hotkey | F1-AC3 | Mic authorized, API key saved, `hotkeyRegistered == false` | User triggers **启动翻译会话** | Settings window opens in foreground on `通用` page; no session starts. |
| F1-E5: Start and stop when ready | F1-AC4 | Mic authorized, API key saved, hotkey registered | User triggers **启动翻译会话**, then **停止翻译会话** | Engine session starts with Settings closed; menu title switches to **停止翻译会话**; clicking again stops cleanly. |
| F1-E6: Language change during PTT hold | F1-AC6 | Session running; `targetLanguage == "en"`; `isPTTPressed == true` | User picks `ja` in target language submenu | `targetLanguage` stays `"en"`; session is not restarted; hold-blocked error message is recorded. |
| F1-E9: Footer quit safety | F1-AC10 | Session running with `isPTTPressed == true` | User triggers **退出 Sonlo** (`⌘Q`) | Safety teardown sends `lock` command to engine, unregisters hotkey, hides HUD, and invokes application termination. |
| F1-E10: Microphone submenu verbatim switch & restart item | F1-AC9 | Session running; device snapshot contains `"  USB Mic  "` | User selects `"  USB Mic  "` in microphone submenu | `selectedInputDeviceName` persists verbatim as `"  USB Mic  "`; menu root title shows `"麦克风：  USB Mic  "`; Group 1 exposes **重启会话以生效** which restarts the running session. |
| F1-E11: Mock check for updates without version row | F1-AC10 | Ready idle menu | User inspects Group 3 and triggers **检查更新…** | No version number row exists in the menu; mocked update-check callback is invoked once without starting a session or opening Settings. |
| F1-E12: Minimalist menu excludes Settings-only controls | F1-AC10 | Ready idle menu with all prerequisites met | User inspects top-level menu items | Menu contains only the 3 clean groups (`Sonlo · 未启动` header, `启动翻译会话`, separator, `翻译配置` header, `翻译至英语`, `翻译服务：Gemini Live`, `麦克风：跟随系统默认`, separator, `打开 Sonlo…`, `检查更新…`, `退出 Sonlo`) with zero toggle switches, zero keycaps, and zero transcript rows. |

---

### Feature 2: Compact Native Settings Window

#### User story

> To configure shortcuts, languages, audio devices, permissions, and API credentials without hunting across duplicated dashboard cards,
> as a macOS Sonlo user,
> I want a compact, native three-page Settings window with clear grouped controls.

- **Related success criteria.** `SC1`, `SC2`, `SC3`, `SC5`, `SC6`
- **Boundaries and dependencies.** Preserves single-window reuse, standard main menu shortcuts, Keychain-only secret handling, and verbatim physical mic name persistence.

#### Rules

- **F2-AC1.** The Menu Bar, `⌘,` and app reopen share one Settings window (820×600 pt, minimum 700×460 pt). A full-height 198 pt material sidebar leaves space for the traffic lights and shows Sonlo branding. Its 36 pt rows use 22 pt colored icons and a rounded selection. The window title and leading semibold heading track the selected page. Grouped controls use 20 pt horizontal insets and follow system appearance.
- **F2-AC2.** Opening or deminiaturizing the Settings window refreshes microphone permission status (read-only) and triggers a non-blocking device snapshot query. Closing the window hides it without releasing reuse and clears any unsaved API key draft.
- **F2-AC3.** The `通用` page uses native grouped form rows for: (a) One inline push-to-talk shortcut recorder; (b) Target language display and button opening a searchable full-language picker sheet across all supported languages (matching code, English name, and Chinese name, displaying a native empty-search state when 0 results match, with zero nested scroll views); and (c) `待机时隐藏悬浮窗` toggle (default `false`).
- **F2-AC4.** The `音频` page uses native grouped form rows for: (a) Microphone permission status with **请求权限** (only when not yet determined), **打开系统设置** (when denied or restricted), and refresh button; (b) Input microphone picker (`跟随系统默认麦克风`, all physical mics with exact name preservation, offline label for missing saved device) plus loopback warning when the system default input is a virtual device; (c) `扬声器监听` toggle plus current output route and echo cancellation status; (d) inline **重启会话以生效** prompt when input mic or speaker monitor changed during a running session; and (e) `Sonlo Virtual Mic` status, refresh check, **打开音频 MIDI 设置**, and a collapsible setup guide disclosure shown when virtual mic is not ready.
- **F2-AC5.** The `模型` page (internal route `.apiKey`) lists Gemini Live and Gemini Live Translate in separate rows with one shared Google key, Keychain status, privacy and usage costs. Show **删除已存密钥** only for a stored key. **添加密钥…** and **替换密钥…** open or focus one separate, closable window with a secure field. Never display the stored key. Disable **保存到钥匙串** for blank or whitespace-only input. A failed write shows an error in the editor and keeps the draft for retry, including during replacement. Success, Cancel, Esc or closing either window clears the draft and closes the editor.
- **F2-AC6.** Standard Edit shortcuts (`⌘Z`, `⇧⌘Z`, `⌘X`, `⌘C`, `⌘V`, `⌘A`), App shortcuts (`⌘,`, `⌘Q`), and Window shortcuts (`⌘W`, `⌘M`) work via the app main menu and active text field responder in all text and secure inputs.
- **F2-AC7.** Each row shows the provider, settings and an enable switch. With no key, enabling a model opens the key editor. Enable it only after a successful save. Keep the key when disabling a model.
- **F2-AC8.** Mark one enabled model **默认** and show **设为默认** on other enabled rows. Settings and **翻译服务** save the same selection. Changing it restarts an active session once. Block changes during push-to-talk and require another default before disabling the current one.
- **F2-AC9.** Show the current shortcut in one row. Click it to show **按下快捷键…** in place. Save a valid, conflict-free shortcut as soon as registration succeeds. Omit the green press effect, success line, long instructions, and separate cancel button. Esc, a click outside the editor, or loss of focus cancels the edit.
- **F2-AC10.** Check Fn access when **通用** appears or regains focus. If access is missing, show **使用 Fn 需授权** and **去授权** before recording. If the user tries to record or restore Fn without access, end recording and show a modal alert. Explain why Fn needs access. **去授权** opens Accessibility in System Settings. **取消** closes the alert. Keep ordinary shortcuts available after dismissal. Never replace a working shortcut or stop a session for an unauthorized Fn, including **恢复默认 Fn**. After a grant, retry an already saved Fn. Keep any other saved shortcut.
- **F2-AC11.** Show invalid input in the field. Expand the row only for conflicts. Block reserved shortcuts. For a warning, offer **仍要使用** and **重新录制**. Keep the previous binding until registration succeeds.

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F2-E1: Single window reuse across pages | F2-AC1, F2-AC2 | Settings closed | Open Settings on `模型`, then open on `音频`, close window, reopen on `通用` | Same `NSWindow` instance reused all 3 times; page updates to match each request; `draftAPIKey` cleared on close. |
| F2-E2: Full language search match and empty state | F2-AC3 | User opens language picker sheet from `通用` | User types `"ja"` then types `"zzzzzz"` | `"ja"` filters to Japanese entries without nested scroll containers; `"zzzzzz"` shows native empty-search state (`ContentUnavailableView`). |
| F2-E3: Exact physical mic name preserved | F2-AC4 | Device list contains `"  USB Mic  "` | User selects `"  USB Mic  "` and restarts app | Saved and reloaded `selectedInputDeviceName` equals `"  USB Mic  "` verbatim without trimming. |
| F2-E4: API key blank rejection | F2-AC5 | Gemini Live editor open; `draftAPIKey == "   "` | User inspects **保存到钥匙串** button | Button is disabled; Keychain state remains unchanged. |
| F2-E5: API key save and draft wipe | F2-AC5 | Gemini Live editor open; `draftAPIKey == "AIza-demo-key"` | User clicks **保存到钥匙串** | Key saved to Keychain; `hasAPIKey == true`; `draftAPIKey` immediately cleared to `""`; secret text never shown on screen. |
| F2-E6: Main menu paste in SecureField | F2-AC6 | Settings window key; `SecureField` is First Responder | User presses `⌘V` and `⌘A` | First Responder handles paste and select-all cleanly through app main menu actions. |
| F2-E7 | F2-AC7 | No Google key | Enable Live Translate, cancel, then retry and save | Cancel leaves both off. Saving enables Live Translate. |
| F2-E8 | F2-AC7, F2-AC8 | Both enabled, Live selected | Select Live Translate in Settings, turn off Live and reopen the app | Only Live Translate appears in the service menu and remains checked. The key remains stored. |
| F2-E9 | F2-AC8 | Both enabled, Live selected | Hold push-to-talk and select Live Translate in the menu, then release and retry | The first attempt leaves Live running. The second restarts once and marks Live Translate as default in Settings. |
| F2-E10 | F2-AC8 | Live selected | Try to turn off Live | Live stays enabled and selected. |
| F2-E11 | F2-AC9, F2-AC10 | Fn access missing | Open **通用**, click the shortcut and press an available F8 | Access hint appears before the click. F8 replaces the old key without a system prompt or success message. |
| F2-E12 | F2-AC9 | F8 saved | Start separate edits and press Esc, click another row, or switch apps | Each edit ends. F8 works again. |
| F2-E13 | F2-AC10 | F8 active during translation, no Fn access | Deny access via **去授权**, then try Fn or reset | Sonlo shows the permission alert. Cancel leaves F8 active and translation running. Only **去授权** opens System Settings. |
| F2-E14 | F2-AC10 | Saved Fn unavailable | Grant access and return to **通用** | The hint disappears. Sonlo retries Fn without another click. With F8 saved, F8 stays active. |
| F2-E15 | F2-AC11 | F8 saved | Try a bare letter, then a reserved shortcut | The field rejects the letter. Only the conflict expands the row. Neither replaces F8. |
| F2-E16 | F2-AC11 | macOS assigns Fn another action and access is granted | Record Fn and choose **重新录制**, then record Fn again and choose **仍要使用** | Retry leaves F8 saved. Confirmation saves Fn only if registration succeeds. |

#### Shortcut transitions

| Current state | Event | Result |
| --- | --- | --- |
| Idle | Click shortcut | Listen in place |
| Listening | Invalid key | Keep listening with inline feedback |
| Listening or confirming a warning | Fn access is missing | End the edit, restore the saved shortcut, and show the permission alert. Leave the session running. |
| Listening | Blocking conflict or registration failure | Show conflict and allow retry |
| Listening | Warning | Wait for a choice |
| Warning | Confirm | Save on success. Show a conflict on failure |
| Conflict or warning | Retry | Listen again |
| Listening | Valid key registers | Save and return to idle |
| Any edit | Cancel | Restore the saved shortcut and return to idle |

---

### Feature 3: Hybrid Adaptive Floating HUD

#### User story

> To see whether translation is active and read live bilingual captions without blocking my meeting window or losing keyboard focus,
> as a macOS Sonlo user,
> I want a floating HUD that stays minimal when idle and expands automatically to fit live captions.

- **Related success criteria.** `SC1`, `SC4`, `SC5`
- **Boundaries and dependencies.** Uses a single reusable non-activating `NSPanel`. Idle visibility defaults to `hideHUDWhenIdle == false`; post-turn caption linger is `6 seconds`.

#### Rules

- **F3-AC1.** The HUD uses a single reusable non-activating `NSPanel` (`canBecomeKey == false`, `canBecomeMain == false`, `.nonactivatingPanel`, `.floating` level, visible across Spaces and full-screen auxiliary windows, draggable by background).
- **F3-AC2.** HUD presentation follows the four-state model below (`Hidden`, `CompactPill`, `LiveCaption`, and degraded-warning visibility override).
- **F3-AC3.** In `CompactPill` state, the HUD renders a single compact row (status dot, short status or hotkey cap, and target language badge) sized to its intrinsic content height (`<= 44pt`) and bottom-centered above the screen visible frame unless dragged by the user.
- **F3-AC4.** In `LiveCaption` state, the HUD dynamically resizes its panel height to fit wrapped original speech (up to 2 lines) and translated output (up to 3 lines) plus optional degraded warning without clipping any visible line. Panel width stays bounded (`<= 420pt`).
- **F3-AC5.** After a turn completes and the session returns to `ready` or `passthroughIdle` (`isPTTPressed == false`), the HUD keeps the latest caption visible for `6 seconds`, then transitions to `CompactPill` (when `hideHUDWhenIdle == false`) or `Hidden` (when `hideHUDWhenIdle == true` and no degraded warning is active). Starting a new PTT press cancels any pending collapse timer immediately.
- **F3-AC6.** Whenever `connectionDegradedMessage` is non-empty during an active session, the HUD remains visible (overriding `hideHUDWhenIdle == true`) and shows the compact amber warning line until `connectionDegradedMessage` clears or the session stops.
- **F3-AC7.** When macOS Reduce Motion is enabled, state transitions avoid spring or slide motion and use subtle crossfade or immediate frame updates.

#### State transition table

| Current state | Trigger event | Guard condition | Next state | Observable HUD outcome |
| ------------- | ------------- | --------------- | ---------- | ---------------------- |
| `Hidden` | Session starts (`connecting`, `ready`, or `passthroughIdle`) | `hideHUDWhenIdle == false` | `CompactPill` | Panel appears at bottom center as a slim single-row pill without stealing focus. |
| `Hidden` | Session starts (`connecting`, `ready`, or `passthroughIdle`) | `hideHUDWhenIdle == true` and no degraded warning | `Hidden` | Panel stays hidden while armed idle. |
| `Hidden` or `CompactPill` | State enters `translating`, `tail`, or `passthroughLive`, or non-empty transcript arrives | `isSessionRunning == true` | `LiveCaption` | Panel expands smoothly to fit status header and live transcript lines without clipping. |
| `Hidden` | `connectionDegradedMessage` becomes non-empty | `isSessionRunning == true` | `CompactPill` (with warning row) | Panel appears despite `hideHUDWhenIdle == true` so the user sees the degraded network warning. |
| `LiveCaption` | Turn ends and state returns to `ready` or `passthroughIdle` | `isPTTPressed == false` | `LiveCaption` (linger timer starts) | Caption stays readable for `6 seconds`. |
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
| F3-E4: Post-turn collapse | F3-AC5 | `LiveCaption` with completed turn; state returns to `ready`; `hideHUDWhenIdle == false` | `6 seconds` elapse with no new PTT press | Panel collapses to `CompactPill`. |
| F3-E5: Degraded warning overrides hidden idle | F3-AC6 | Session in `ready`; `hideHUDWhenIdle == true`; HUD currently `Hidden` | `connectionStatus(degraded: true, ...)` arrives | HUD becomes visible with amber warning row; when `degraded: false` arrives, HUD returns to `Hidden`. |
| F3-E6: Screen lock hides HUD immediately | F3-AC2 | HUD visible in `LiveCaption` | `screenLocked` safety event triggers | PTT releases, engine receives `lock`, session resets to `disconnected`, and HUD hides immediately. |

---

### Feature 4: Native macOS Craft and Accessibility Guardrails

#### User story

> To have Sonlo look and behave like a first-party macOS utility in Light Mode, Dark Mode, larger text sizes, and VoiceOver,
> as a macOS Sonlo user,
> I want native system typography, semantic colors, accessible controls, and unobstructed window chrome.

- **Related success criteria.** `SC3`, `SC5`
- **Boundaries and dependencies.** Applies to the native Menu Bar dropdown, Settings window, and Floating HUD on macOS 14.0 and newer.

#### Rules

- **F4-AC1.** All surfaces adapt automatically to macOS Light Mode, Dark Mode, and Increased Contrast using system materials, system semantic colors, and Dynamic Type text scaling rather than hardcoded RGB palettes or fixed pixel font sizes.
- **F4-AC2.** Every icon-only control (refresh, dismiss alert, clear search) exposes a descriptive Chinese accessibility label for VoiceOver, and every picker or toggle inside Settings exposes a clear visible and accessible label.
- **F4-AC3.** Empty search states in the full language picker display a clear native empty-state message including the unmatched query.
- **F4-AC4.** Window titlebar and sidebar spacing respects standard macOS safe areas so no content overlaps window traffic-light controls at any supported window size (`>= 700×460 pt`).

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F4-E1: VoiceOver on icon actions | F4-AC2 | User focuses the device refresh button or banner dismiss button with VoiceOver | VoiceOver reads the control | Control announces its descriptive Chinese action title rather than a raw symbol name or unlabeled button. |
| F4-E2: Light and Dark contrast | F4-AC1 | User switches macOS between Light Mode and Dark Mode | Menu Bar dropdown, Settings window, and Floating HUD render | Surfaces adapt automatically using system materials and semantic foreground styles with readable contrast and zero hardcoded light-only or dark-only fills. |
| F4-E3: Empty language search presentation | F4-AC3 | User opens the full language picker sheet | User enters `"zzzzzz"` | Picker displays a native empty-state view explaining no languages match `"zzzzzz"`. |
| F4-E4: Window chrome clearance | F4-AC4 | Settings window opens at default (`820×600 pt`) and minimum (`700×460 pt`) sizes | Sidebar and form content render | Native macOS window chrome separates traffic lights from content with zero overlap. |
