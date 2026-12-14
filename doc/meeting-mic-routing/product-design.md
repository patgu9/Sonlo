# Product design: Check the meeting microphone on macOS

- Status: Assumed (unattended)
- Mode: Builder
- Date: 2026-12-15

## Problem statement

A meeting participant sees **已就绪** in Sonlo. They still need to check which microphone the meeting uses. The setup guide with that instruction disappears when the driver is ready.

**Evidence.** [Audio settings](../../apps/macos/Sources/SonloMacCore/UI/Settings/AudioSettingsView.swift) show the driver check from [the audio backend](../../crates/sonlo-audio/src/lib.rs). The [controlled check](plan.md) identifies an input for a known process. It does not identify a call or browser tab.

## How it works

1. Open **音频** and find **虚拟麦克风**. Check driver readiness separately from the meeting input (F1, SC1).
2. If the driver needs attention, follow the setup guide and refresh. Open the meeting app's audio settings. Check its microphone and select **Sonlo Virtual Mic** to send translated speech (F1, SC2).

## Scope

Extend [audio settings F2-AC4](../macos-ui-redesign/product-design.md) with local guidance. Do not monitor processes, listen to audio, change devices, request permissions or add telemetry. A wrong-device warning requires evidence of the input used by the specific call. No current source meets this condition.

## Assumptions and limits

Assumed default (TBD): Keep the meeting input unknown and the manual check visible in all driver states. This makes the check available after installation. Verify that a refresh cannot promote readiness to a meeting result. A shared audio process can serve several clients. Test any future automatic warning with a verified link between the audio stream and the intended call.

## Success criteria

| ID | Check window | Pass condition |
| --- | --- | --- |
| SC1 | Pre-ship | A controlled client distinguishes device activity, active process input and input device identity. Settings never infer a meeting result from driver status. |
| SC2 | Pre-ship | At 700 pt width, the audio page gives a readable manual check outside the setup guide, including after recovery. |

## F1. Check the meeting input

> To send translated speech, as a meeting participant, I want to see what I must check in the meeting app.

- **F1-AC1.** Show an explicit unknown meeting input independently of driver status. Never claim success or a mismatch from device availability, global activity or an unrelated process.
- **F1-AC2.** Direct the user to the meeting app's audio settings and name **Sonlo Virtual Mic** as the microphone for translated speech. Keep the existing refresh and driver setup actions.

| Example | Rules | Given | When | Then |
| --- | --- | --- | --- | --- |
| F1-E1 | F1-AC1, F1-AC2 | No snapshot | Open audio settings | Driver check pending, meeting input unknown, manual check available. |
| F1-E2 | F1-AC1, F1-AC2 | Driver unavailable | Refresh | Keep setup guidance and the manual check. Meeting input stays unknown. |
| F1-E3 | F1-AC1, F1-AC2 | Driver becomes ready | Refresh again | Show driver readiness. Keep the unknown meeting input and manual check outside the collapsed or absent guide. |
