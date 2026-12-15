# Product design: Local engine compatibility and reply matching

- Status: Assumed (unattended)
- Mode: Builder
- Date: 2026-12-15

## Background

In revision 212b1566, ProcessEngineClient sends the key with its first command.
A device refresh waits for the helper to exit and accepts the first snapshot.
An old helper can therefore receive the key before Sonlo detects a mismatch.
A stalled helper can leave refresh pending.

## Solution design

### Recommendation

Check the bundled engine on each launch. Accept only replies for the current
operation. Tell the user when the engine is incompatible or stops responding.

### How it works

1. When you refresh devices or start translation, Sonlo checks compatibility (F1, SC1).
2. A compatible engine returns devices or accepts your session settings (F1, SC2).
3. On failure, Sonlo ends the attempt. You can retry after a timeout or install
   a matching app bundle after a version error (F1, SC3).

### Scope

This private helper change extends the engine checks in the macOS UI design, SC1.
Keep the current settings, Keychain storage, permissions, and push-to-talk rules.
Do not restart the helper automatically or send raw audio through this channel.

### Assumptions and limits

- Assumed default (TBD): Allow 3 seconds for compatibility and 10 seconds per local
  request after that. This bounds a stall without setting a cloud connection limit.
  Slow devices may exceed the limit. Check the packaged helper and simulate delays.
- Assumed default (TBD): Reject older helpers without a fallback. A fallback
  could send the key before the app knows which settings the helper supports.

### Success criteria

| ID | Check window | Pass condition and method |
| --- | --- | --- |
| SC1 | Pre-ship | A pipe trace shows zero keys before compatibility and zero raw audio frames. An old peer cannot start a session. |
| SC2 | Pre-ship | Shared examples and offline processes preserve device data, model, voice, and control events. A wrong reply cannot change the result. |
| SC3 | Pre-ship | Simulated delays and invalid replies produce one safe failure. A late reply cannot undo it. |

## Requirements

### F1 Local requests

> To use my selected settings safely, as a Sonlo user, I want the app to detect an incompatible engine before it starts translation.

| Rule | Example | Expected result |
| --- | --- | --- |
| F1-AC1 Check version and required capabilities before each operation. | F1-E1 A matching helper supports the selected model and voice. | Start once with both values. A refresh returns its matching snapshot without a key. |
| F1-AC1 | F1-E2 The helper is old, has a different version, or lacks a required capability. | Report incompatibility. Send no key and start no session. |
| F1-AC2 Complete each request at most once with the matching reply before its deadline. | F1-E3 An unrelated failure precedes the correct result. A duplicate follows. | Only the correct result takes effect. Session events remain separate from replies. |
| F1-AC2 | F1-E4 A matching reply arrives just before the deadline, exactly at it, or later. | Accept only the first case. At or after the deadline report a timeout. A fresh attempt can succeed. |
| F1-AC3 Fail safely on a broken exchange. | F1-E5 An invalid frame arrives or the pipe closes before a reply. | End the attempt without showing frame contents. Keep the previous device list. |
| F1-AC3 | F1-E6 The user locks the screen during launch or while speaking. | Cancel pending launch or release and mute the active session. Ignore later replies. |
