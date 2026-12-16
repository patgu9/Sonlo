# Product design: Sonlo macOS UI and user flow redesign

- Status: Assumed (unattended)
- This revision covers SC8, SC9, F1-AC9 and F2-AC12 through F2-AC16. Other agreed decisions stand.
- Mode: Builder
- Date: 2026-12-15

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
- **Voice selection.** At `bad1bfc`, a user who wants the same voice after a model switch must select it twice. The supplied screenshot shows two key menus for one credential. The key status starts well to the right of the model names. The user expects the active model to determine the available voices. Both Gemini models share one choice. The names in the screenshot illustrate the layout only.
- **Constraints.**
  - macOS 14.0 minimum compatibility with zero third-party frameworks.
  - Quiet menu-bar-only launch must never open a window, request microphone permission, or capture audio at startup.
  - macOS Keychain-only API key storage and automatic mute on screen lock or sleep remain unchanged.

### Value over alternatives

Compared with the earlier four-page dashboard or a dense custom popover card, pairing a minimalist native macOS menu bar dropdown (exposing only daily meeting controls and device, language and translation submenus) with a compact four-page native Settings window and adaptive Floating HUD removes duplicate controls, eliminates custom popover focus quirks, shortens first-time setup to one guided path, and gives macOS users native system styling across Light and Dark appearances.

## Solution design

### Recommendation

Adopt the three-surface native macOS architecture:

1. Use a minimalist native macOS `NSMenu` dropdown (`NSStatusItem.menu`) with native macOS 14 section headers, SF Symbols, and a 3-group action-first structure: live session status & start/stop toggle (plus conditional attention items), active translation configuration (`翻译至<语言>` `>`, `翻译服务：<模型>` `>`, `麦克风：<设备>` `>`), and app actions (`打开 Sonlo… ⌘,`, `检查更新…` mocked placeholder in v1, `退出 Sonlo ⌘Q`).
2. Keep the native macOS sidebar Settings window (`通用`, `音频`, `模型`, `音色选择`) using standard grouped forms for all infrequent configuration, switches (`扬声器监听`, `待机时隐藏悬浮窗`), full language search, virtual mic setup, and Keychain API key management.
   Switch translation models on **模型**, on **音色选择**, or in the menu bar. **音色选择** lists only the voices that model supports. Both Gemini models share the Gemini catalog and the saved choice.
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
8. **Voice selection.** Open **音色选择**. Keep the selected model or switch to another enabled model. Preview a voice and select its name. The checked name moves directly below **默认音色**. If the list fails, retry or choose **默认音色**. The next session uses the saved choice (`F5`, `SC7`).

9. **Fn recovery.** If access ends during speech, Sonlo releases Fn or stops the session. After access returns, press Fn again to speak (`F2`, `SC7`).

### Scope

- **Audience.** macOS users running Sonlo during live voice or video meetings.
- **Smallest usable outcome.** Native 3-group macOS menu bar dropdown (`NSMenu`), compact four-page Settings window, and hybrid adaptive Floating HUD with passing unit, UI lifecycle, and packaged bundle smoke checks.
- **Included features.** `F1` (Native macOS Menu Bar Dropdown), `F2` (Compact Native Settings Window), `F3` (Hybrid Adaptive Floating HUD), `F4` (Native macOS Craft and Accessibility Guardrails), and `F5` (Voice selection).
- **Removals and mergers.**
  - Move voice controls out of both model rows. Replace the two key menus with one shared Google key row. Retain the legacy voice records.
  - Remove the standalone `总览` dashboard page; keep session start/stop and readiness routing in the Menu Bar (`F1`).
  - Remove the custom `NSPopover` Control Center UI (`MenuBarPopoverView`, `PopoverHostingController`, `ReadinessChecklistView`, `AudioOutputAdvisoryView`) in favor of native `NSMenu`.
  - Removed IDs (never reused): `F1-AC5`, `F1-AC7`, `F1-AC8`, `F1-E7`, `F1-E8` (popover-only advisory card, menu bar switches/keycaps, and popover banner/footer layout). Both `扬声器监听` and `待机时隐藏悬浮窗` remain exclusively in Settings (`F2`).
  - Merge `音频与语言` and `权限与设备` into `通用` (hotkey, full target language picker, HUD behavior) and `音频` (microphone permission, physical input mic, speaker monitor, virtual mic status and setup disclosure).
  - Remove custom bordered dashboard cards, hardcoded colors, fixed pixel font sizes, and the nested language scroll box.
- **Non-goals.**
  - Limit engine and Rust changes to physical microphone identity. Keep driver packaging unchanged.
  - No real auto-updater framework or network update check in v1 (`检查更新…` uses a local mocked confirmation handler).
  - No new shortcut types or changes to microphone access.
  - No multi-turn transcript history persistence or export.
  - Local personal voice conversion is enabled under the [personal voice product design](../personal-voice/product-design.md). Other cloud providers remain deferred. Do not list unavailable sources.
  - No Windows UI work.

### Assumptions and limits

- **Fn recovery.** At `6ce73d6`, Sonlo checks access when the user opens Settings. Inference: if access changes during speech, macOS may never deliver the release. The user would have to stop the session.
- Assumed default (TBD): Check access silently during a session with Fn, even without key events. Keep the session after a successful release so the user can resume without setup. Test with simulated access changes. Check physical Fn on macOS separately because the system may delay changes to access.
- **Confirmed user decisions.**
  - Menu bar UI form factor: native macOS `NSMenu` dropdown (`NSStatusItem.menu`) aligned with Superwhisper's clean 3-group menu layout, keeping the four-page Settings window (`F2`) and hybrid adaptive Floating HUD (`F3`).
  - Minimalist menu bar exposure: expose live session status header, **启动/停止翻译会话** (plus conditional attention/restart items when abnormal), **翻译至<语言> (`>`)**, **翻译服务：<模型|未配置> (`>`)**, **麦克风：<设备|跟随系统默认> (`>`)**, **打开 Sonlo… (`⌘,`)**, **检查更新…** (mocked), and **退出 Sonlo (`⌘Q`)**. Exclude `扬声器监听`, `待机时隐藏悬浮窗`, hotkey keycaps, live transcript preview, and version number row from the menu bar.
  - Edit the shortcut in one row. Check Fn access on entry to **通用**. Only **去授权** requests access.
  - Settings window navigation: full-height sidebar with four pages (`通用`, `音频`, `模型`, `音色选择`) and native grouped forms.
  - Both Gemini models use their own default sound until the user selects a named voice. On upgrade, use the previous default translation model's choice. Keep both old records.
  - Floating HUD mode: hybrid adaptive (slim compact pill when idle with an optional hide-when-idle toggle; expands cleanly during speech and live captions).
  - Post-turn caption linger duration: `6 seconds` after returning to idle before collapsing from `LiveCaption` to `CompactPill` (or `Hidden` when hide-when-idle is enabled).
  - Default `hideHUDWhenIdle`: `false` (show the slim compact pill while a session is running and idle; user can opt into hiding with one toggle in Settings).
- **Riskiest assumption and validation plan.** Updating the input microphone submenu after an asynchronous `menuWillOpen(_:)` device query must keep the open `NSMenu` stable without dropping submenu tracking or altering exact verbatim physical mic names. Validate with automated macOS UI lifecycle tests and live launch inspection on macOS.

- **Microphone identity.** Two USB inputs can have the same name. The old choice recorded only that name (F1-E10). A user who unplugs one might start a meeting on the other. Use the stable device identifier (UID) for each fixed input.
- Assumed default (TBD): After a snapshot shows two or more exact matches for an old name, require a manual choice even after relaunch. Unplugging one device cannot establish which one the user meant.
- Assumed default (TBD): Distinguish identical labels with a stable hint. Keep unavailable choices visible and let the user refresh or select another input. A backend without stable identifiers can still follow the system default.
- **Migration limit.** A unique name on the first successful match cannot prove historical ownership. Test zero, one and two exact matches, then replace the selected device with a namesake.

- **Voice migration risk.** A previously saved voice could return after a reset. Test a conflicting pair, reset, switch models and relaunch twice. Check that neither old record changes.

### Success criteria

| ID | Check window | Desired outcome and pass condition | Measurement context and method |
| -- | ------------ | ---------------------------------- | ------------------------------ |
| SC1 | Pre-ship | Quiet launch, safety teardown on screen lock, sleep, or quit, and existing engine and packaged bundle smoke checks pass with zero regressions. | Automated macOS test suite and packaged `.app` smoke check. |
| SC2 | Pre-ship | A user with missing microphone permission, missing API key, or unbound hotkey reaches the exact setup page in 1 click from the Menu Bar without dead-end errors or automatic OS permission prompts. | Automated UI lifecycle tests covering all 3 prerequisite failure paths plus live launch verification. |
| SC3 | Pre-ship | Settings window contains exactly 4 pages (`通用`, `音频`, `模型`, `音色选择`) with one shared model selection and no duplicate voice or key controls, single-window reuse, working Edit, App, and Window shortcuts, and draft secret clearing on close. | Automated UI lifecycle tests and visual inspection in Light and Dark appearances. |
| SC4 | Pre-ship | Floating HUD never steals focus, renders distinct `Hidden`, `CompactPill`, `LiveCaption`, and degraded-warning states, and resizes dynamically without clipping 2-line input and 3-line output transcripts. | Automated HUD state and visibility tests plus live visual layout check across short and long bilingual captions. |
| SC5 | Pre-ship | All macOS surfaces pass native HIG, Light and Dark appearance, Dynamic Type, Reduce Motion, VoiceOver accessibility, and modern SwiftUI engineering review checks. | Independent review against project SwiftUI guidelines and live visual verification. |
| SC6 | Pre-ship | A valid shortcut takes one click and one key sequence. Canceling or trying an unauthorized Fn leaves the saved shortcut and active session intact. | Test with and without access, then check focus changes and the return from System Settings on macOS. |
| SC7 | Pre-ship | The current model determines the list. Both Gemini models share one choice. Preview changes no setting. Each new session uses the selected name or leaves the sound to the model. | Check migration, relaunch, captured session starts, request counts, and interrupted playback. |
| SC8 | Pre-ship | Both controls select the same physical input. Each start uses the saved UID or fails. Only an explicit default choice follows the system. | Replay device lists and session starts through the app, helper and capture selector. Check same-name hardware on macOS before release. |
| SC9 | Pre-ship | Sonlo never reports partial Fn coverage as ready. Loss of access ends speech. Recovery alone starts zero turns. | Simulate failures in both registrations, loss of access without key events, release failure, and late events after recovery. |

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
- **F1-AC9.** Group 2 includes a cascading **输入麦克风** submenu (`>`) whose root title displays `麦克风：<activeDevice>`, where `<activeDevice>` is the selected physical microphone name verbatim (appending `（离线）` when absent from the loaded snapshot), or `<defaultMicName>（默认）` when following system default and a default physical mic is known, or `跟随系统默认` before a snapshot loads. The submenu lists `跟随系统默认麦克风`, all detected physical microphones (exact verbatim names preserved, default tagged `（默认）`, active selection marked `.on`), an offline item if a saved device is unplugged, a separator, and **刷新设备列表**. Use the same device identity and switch rules as F2-AC12 and F2-AC13. When the user selects a device, save its UID and display name. If a session is running and audio config now differs (`needsSessionRestartForAudioChange == true`), Group 1 exposes an actionable **重启会话以生效** item.
- **F1-AC10.** The native menu follows a 3-group action-first layout with native macOS 14 section headers, template SF Symbols, and separators:
  - Group 1 (Session & Status): native status section header (`Sonlo · 待完成配置` when stopped with missing prerequisites, `Sonlo · 未启动` when stopped and ready, or `Sonlo · <statusLabel>` when running), **启动翻译会话** / **停止翻译会话**, plus conditional attention items only when needed (**重启会话以生效**, missing prerequisite items, or a concise clickable error/degraded notice opening Settings). The status bar button tooltip mirrors `<statusHeader> · <languageRootTitle>`.
  - Group 2 (Configuration): native `翻译配置` section header followed by **翻译至<语言>** (`>`), **翻译服务：<默认模型|未配置>** (`>`), and **麦克风：<当前设备>** (`>`) submenus. **翻译服务** lists enabled models, checks the default, updates its root title in place while open, and opens **模型** through **管理模型…**. The menu omits `扬声器监听`, `待机时隐藏悬浮窗`, hotkey keycaps, and live transcript previews.
  - Group 3 (App): **打开 Sonlo…** (`⌘,`, opens reusable Settings window), **检查更新…** (invokes a mocked update-check handler presenting a non-destructive up-to-date notice, with no version label row), and **退出 Sonlo** (`⌘Q`, runs synchronous safety teardown `.appWillTerminate` before terminating).

The [optional language trial](../live-language/product-design.md) extends F1-AC6 only when explicitly enabled.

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
> I want a compact, native four-page Settings window with clear grouped controls.

- **Related success criteria.** `SC1`, `SC2`, `SC3`, `SC5`, `SC6`, `SC7`, `SC8`, `SC9`
- **Boundaries and dependencies.** Preserves single-window reuse, standard main menu shortcuts, Keychain-only secret handling, and verbatim physical mic name persistence.

#### Rules

- **F2-AC1.** The Menu Bar, `⌘,` and app reopen share one Settings window (820×600 pt, minimum 700×460 pt). A full-height 198 pt material sidebar leaves space for the traffic lights and shows Sonlo branding. Its 36 pt rows use 22 pt colored icons and a rounded selection. The window title and leading semibold heading track the selected page. Grouped controls use 20 pt horizontal insets and follow system appearance.
- **F2-AC2.** Opening or deminiaturizing the Settings window refreshes microphone permission status (read-only) and triggers a non-blocking device snapshot query. Closing the window hides it without releasing reuse and clears any unsaved API key draft.
- **F2-AC3.** The `通用` page uses native grouped form rows for: (a) One inline push-to-talk shortcut recorder; (b) Target language display and button opening a searchable full-language picker sheet across all supported languages (matching code, English name, and Chinese name, displaying a native empty-search state when 0 results match, with zero nested scroll views); and (c) `待机时隐藏悬浮窗` toggle (default `false`).
- **F2-AC4.** The `音频` page uses native grouped form rows for: (a) Microphone permission status with **请求权限** (only when not yet determined), **打开系统设置** (when denied or restricted), and refresh button; (b) Input microphone picker (`跟随系统默认麦克风`, all physical mics with exact names and the selection rules in F2-AC12 and F2-AC13, offline label for missing saved device) plus loopback warning when the system default input is a virtual device; (c) `扬声器监听` toggle plus current output route and echo cancellation status; (d) inline **重启会话以生效** prompt when input mic or speaker monitor changed during a running session; and (e) `Sonlo Virtual Mic` status, refresh check, **打开音频 MIDI 设置**, and a collapsible setup guide disclosure shown when virtual mic is not ready.
- **F2-AC5.** The `模型` page (internal route `.apiKey`) lists Gemini Live and Gemini Live Translate in separate rows with one shared Google key, Keychain status, privacy and usage costs. Show **删除已存密钥** only for a stored key. **添加密钥…** and **替换密钥…** open or focus one separate, closable window with a secure field. Never display the stored key. Disable **保存到钥匙串** for blank or whitespace-only input. A failed write shows an error in the editor and keeps the draft for retry, including during replacement. Success, Cancel, Esc or closing either window clears the draft and closes the editor.
- **F2-AC6.** Standard Edit shortcuts (`⌘Z`, `⇧⌘Z`, `⌘X`, `⌘C`, `⌘V`, `⌘A`), App shortcuts (`⌘,`, `⌘Q`), and Window shortcuts (`⌘W`, `⌘M`) work via the app main menu and active text field responder in all text and secure inputs.
- **F2-AC7.** Each model row shows its provider, model name, default action or status when enabled, and enable switch. Align the switches and the default controls in columns. Keep voice controls off this page. Place one shared Google key row below the models. Align its label and the explanatory text with the other row labels. Show the key status and one management menu. Adding a key here with no model enabled starts with Live. Replacing a key preserves the enabled models and default. With no key, enabling a model opens the key editor. Enable it only after a successful save. Keep the key when disabling a model.
- **F2-AC8.** Mark one enabled model **默认** and show **设为默认** on other enabled rows. **模型**, **音色选择** and **翻译服务** save the same selection. Changing it restarts an active session once. Block changes during push-to-talk and require another default before disabling the current one.
- **F2-AC9.** Show the current shortcut in one row. Click it to show **按下快捷键…** in place. Save a valid, conflict-free shortcut as soon as registration succeeds. Omit the green press effect, success line, long instructions, and separate cancel button. Esc, a click outside the editor, or loss of focus cancels the edit.
- **F2-AC10.** Check Fn access when **通用** appears or regains focus. If access is missing, show **使用 Fn 需授权** and **去授权** before recording. If the user tries to record or restore Fn without access, end recording and show a modal alert. Explain why Fn needs access. **去授权** opens Accessibility in System Settings. **取消** closes the alert. Keep ordinary shortcuts available after dismissal. Never replace a working shortcut or stop a session for an unauthorized Fn, including **恢复默认 Fn**. After a grant, retry an already saved Fn. Keep any other saved shortcut.
- **F2-AC11.** Show invalid input in the field. Expand the row only for conflicts. Block reserved shortcuts. For a warning, offer **仍要使用** and **重新录制**. Keep the previous binding until registration succeeds.
- **F2-AC12.** Follow the system default on first use and after an explicit reset. Pin only a unique, nonblank, reliable UID. Show the current name verbatim. Distinguish namesakes. Reject changes while PTT is down. A change to the UID or mode requires a session restart. A rename alone does not.
- **F2-AC13.** Migrate a legacy name only on exactly one verbatim physical match with a usable UID. Keep unresolved choices across launches. Block capture on unresolved or unavailable inputs. Never substitute another input. Refresh after reconnection to resume with the same UID. Preserve voice import and reset.
- **F2-AC14.** Fn is ready only when it works both inside Sonlo and in other apps. If either registration fails, remove all parts of that attempt. Keep the saved shortcut.
- **F2-AC15.** During a session with Fn, check access even when no key events arrive. On loss of access, disable Fn. Release a held shortcut once. If release fails, lock and stop the session. If the lock fails, terminate the session.
- **F2-AC16.** When access returns, retry the saved Fn silently. Ignore events from earlier registrations. If Fn is still down, wait for release. Only a new press can start speech. Never restart a stopped session.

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
| F2-E17 | F2-AC1, F2-AC5, F2-AC7 | Both models enabled | Inspect **模型** at 820×600 and 700×460 pt in light and dark appearances | The names fit on one line. The two switches align. One key row has a status and menu. Help wraps without clipping. No voice picker appears. |
| F2-E18 | F2-AC1, F2-AC2 | **模型** selected | Open **音色选择**, close and reopen | One window keeps its minimum size. The title, sidebar selection and keyboard focus track the page. |
| F2-E19 | F2-AC5, F2-AC7 | No key or enabled model | Save a key from the shared row, enable and select Live Translate, then replace the key | Live starts as the default. Replacement leaves both models enabled and Live Translate selected. |
| F2-E20 | F1-AC9, F2-AC12 | A and B both display USB, A is default | Choose B, reorder, rename B, then restart | Both controls mark only B. The next start uses B. The rename alone needs no restart. |
| F2-E21 | F2-AC12 | B is fixed | Try A and default during PTT, then release and choose default | Both attempts leave B intact. After release the next session follows the current default. |
| F2-E22 | F2-AC13 | An old choice is ` USB ` and a voice is saved | Refresh with only `USB`, then one exact match B | Keep the old text and block start until B appears. Import B and preserve the voice. |
| F2-E23 | F2-AC13 | Two devices match an old name | Remove A, relaunch, then choose B | Require a choice until the user selects B. |
| F2-E24 | F2-AC12, F2-AC13 | B is fixed | Unplug B with namesake A present, then reconnect B | Keep B offline and block start. Refresh restores B. Never open A. |
| F2-E25 | F2-AC12, F2-AC13 | A device reports a blank, duplicate or name-derived unreliable ID | Try to pin, migrate or start a fixed choice | Reject each attempt. Keep the saved choice. The user can select the system default. |
| F2-E26 | F2-AC14 | F8 saved | Try Fn with only one or neither registration available, then cancel | Fn stays inactive. F8 works again. |
| F2-E27 | F2-AC14 | Both registrations succeed | Press Fn inside Sonlo, release in another app | One turn starts and ends. |
| F2-E28 | F2-AC15 | Fn held in another app | Access ends without a release event | Sonlo releases once. The session stays open if release succeeds. Loss while idle sends no release. |
| F2-E29 | F2-AC15 | Release fails after loss of access | Sonlo tries to lock | The session stops. If the lock fails, Sonlo terminates the session. |
| F2-E30 | F2-AC16 | Access returns while Fn is down | An old press arrives, then the user releases and presses again | Only the new press starts speech in a running session. A late release cannot end it. |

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
| Fn ready or held | Access ends | Disable Fn. Release if held. Stop if release fails |
| Fn unavailable | Access returns and both registrations succeed | Wait for release if held. Otherwise wait for a new press |
| Waiting for release | Fn goes up | Wait for a new press |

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

### Feature 5. Voice selection

#### User story

> To try voices without leaving the page, as a Sonlo user, I want to switch translation models and find my selected voice at the top of the list.

**Related success criteria.** `SC3`, `SC5`, `SC7`.

#### Rules

- **F5-AC1.** On **音色选择**, let the user switch the current translation model among enabled models. Start with the shared default. Apply the same restart and PTT rules as F2-AC8. Stay on the page. When the model changes from any entry point, stop any sample and show only compatible voices. Both Gemini models share the native Gemini list and choice. Ignore late results for the previous model. Omit the source picker and the separate **当前音色** row.
- **F5-AC2.** On first upgrade, adopt the old default translation model's valid explicit voice. If that model used its default, its choice is invalid, or no model was selected, follow the model default. Preserve both old records. Never import them again after migration or reset.
- **F5-AC3.** Load the Google catalog when the user opens **音色选择** with a configured Gemini model, switches to a model that needs a different list, or retries. Other pages and session startup make no catalog request. Use the stored Google key. Without a model or key, show **前往模型** and send no request. Keep the saved choice visible and allow reset when the list is unavailable. Offer retry for an empty list or failed request.
- **F5-AC4.** Download a public sample only on **试听**. Play at most one sample at a time. Send no key or microphone audio with the sample request. Stop playback and cancel pending playback on stop, selection, page exit, window close or PTT. Block preview while PTT is held. Show an accessible play or stop action with the voice name. Allow retry after a failure.
- **F5-AC5.** Explain when a voice change takes effect. Selecting a voice name or **默认音色** saves the choice immediately. Keep any current session running. Apply the choice at the next session start for either Gemini model. Only a named choice overrides the voice of a compatible model. Explain that samples illustrate the sound and can differ from live speech.
- **F5-AC6.** Keep **默认音色** in row 1. Check exactly one row. Place a selected named voice in row 2 immediately and on reopen. Remove its original occurrence. Show the top of the list after selection. Keep the other names in catalog order. Reset returns all names to catalog order. Preview leaves the order, checkmark and scroll position unchanged. Keep the selected name visible in the list even if the catalog fails.

#### Examples

| ID | Covers | Given | When | Then |
| -- | ------ | ----- | ---- | ---- |
| F5-E1 | F5-AC1, F5-AC3 | Gemini Live selected, key stored, no voice selected | Open **模型**, then **音色选择** | Only the second page requests the list. It shows Gemini Live, **默认音色** and Gemini voices. No source picker or sample download appears. |
| F5-E2 | F5-AC2, F5-AC5 | Both models previously used default | Upgrade, then start each model | Both use their own default. Neither receives a named voice. |
| F5-E3 | F5-AC2 | Live used Sadaltager. Live Translate used default. | Upgrade with Live Translate selected, then switch to Live | Both follow the model default. Both legacy records stay intact. |
| F5-E4 | F5-AC2, F5-AC5 | Live used Kore and Live Translate used Puck. Live was selected. | Upgrade, switch to Live Translate, reset, then relaunch twice | Both first use Kore. Both follow the model default after reset. The old choices stay intact. |
| F5-E5 | F5-AC2 | A missing default model or invalid old choice | Upgrade | Sonlo follows the model default. |
| F5-E6 | F5-AC1, F5-AC3 | No model or no key | Open **音色选择**, use **前往模型**, configure Gemini and return | Only the second attempt requests the catalog. No sample downloads. |
| F5-E7 | F5-AC3, F5-AC5 | Kore saved | Browse offline or receive an empty list, then retry online | Kore remains selected. Reset works offline. Retry can load the list. |
| F5-E8 | F5-AC4 | Kore saved | Play Puck, then another sample, then stop | Only the latest sample can play. Late responses stay silent. Kore remains selected. |
| F5-E9 | F5-AC4 | A sample is loading or playing | Leave the page, close the window or hold PTT in separate trials | Playback stops. PTT blocks another preview until release. |
| F5-E10 | F5-AC4 | The sample fails | Press play again | A fresh download can play. The voice choice stays unchanged. |
| F5-E11 | F5-AC1, F5-AC4, F5-AC5 | Live running with its default voice | Preview Puck and select Kore, then start each model | The preview stops. Live continues without a restart. Both new sessions request Kore. |
| F5-E12 | F5-AC1, F5-AC4 | Kore selected, Puck previewing on Live | Switch to Live Translate in the menu | The model label changes, Puck stops, and Kore stays selected. The page lists only Gemini voices. |
| F5-E13 | F5-AC1, F5-AC3 | The Live list is loading | Change models in the menu and let the old request finish late | A late error or result cannot overwrite the current list. |
| F5-E14 | F5-AC1, F2-AC8 | Live running, both models enabled | Select Live Translate on **音色选择** | The session restarts once. All three entry points show Live Translate. The voice page stays open. |
| F5-E15 | F5-AC1, F2-AC8 | PTT held on Live | Try to select Live Translate on **音色选择**, release PTT and retry | The first attempt changes nothing. The second switches models. Disabled models never appear in the picker. |
| F5-E16 | F5-AC6 | Default selected. The catalog lists Kore, Puck and Zephyr. | Select Zephyr, reopen, then select Puck | **默认音色** stays first. Zephyr appears once in row 2 until Puck replaces it. The remaining rows show Kore and Zephyr. Only Puck is checked. |
| F5-E17 | F5-AC6 | Puck selected in row 2 | Scroll down, preview Zephyr, then select **默认音色** | Preview preserves the view. Reset checks only row 1 and restores Kore, Puck and Zephyr in order. |
| F5-E18 | F5-AC3, F5-AC6 | Saved voice and no network | Open **音色选择**, then reset | The checked name appears below **默认音色** even offline. Reset checks only **默认音色**. |

#### Preview transitions

| Current state | Action or event | Result |
| ------------- | --------------- | ------ |
| Idle or failed | Play with PTT released | Download the requested sample. |
| Loading | Current download succeeds | Play that sample. |
| Loading or playing | Failure | Show a retry hint. |
| Loading or playing | Play another sample | Cancel the first and load the second. Ignore stale callbacks. |
| Loading or playing | Stop, select, switch models, leave, close or press PTT | Return to idle. Discard late results. |
| Playing | Playback ends | Return to idle. |
| Idle | Play while holding PTT | Stay idle and explain how to resume. |
