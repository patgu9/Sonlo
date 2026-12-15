# Switch the target language during a macOS session

- Status: Assumed (unattended)
- Mode: Builder
- Date: 2026-12-15

## Scope and recommendation

[The approved menu contract](../macos-ui-redesign/product-design.md) requires a session restart when the user selects another language. This trial tests whether the user can keep the session open between turns.

The agreed F1-AC6 restart rule stays in effect by default. The trial covers the same selection in the menu and Settings. It does not change microphone access, the selected model, voice, or provider. A language change can still require a new provider connection.

1. With the trial enabled, choose a different language when the session is ready and silent. If the engine lacks support, use the usual restart.
2. Keep the current selection while the engine prepares the language. Block another switch and PTT until the engine replies. Stop and screen lock remain available.
3. Save the selection only when the current request succeeds. Clear the previous captions. Ignore late replies and captions from earlier turns.

## Assumptions and limits

- Assumed default (TBD): Keep this trial off until the owner approves a change to F1-AC6. Verify it with offline engines.
- Assumed default (TBD): Reject busy requests and keep the old selection on failure. If the engine's language is uncertain, stop the session and show an error. The user can restart with the saved language. This prevents speech in the wrong language.
- Assumed default (TBD): Wait up to 15 seconds for confirmation in the trial. This allows time for a connection attempt. Validate the boundary with a controlled timeout. Real network delays remain unmeasured.

## Success criteria

| ID | Check window | Outcome |
| --- | --- | --- |
| SC8 | Pre-ship | The trial saves only a confirmed language. The default path still restarts. |

## F1-AC6 trial examples

To speak to a different listener, as a meeting participant, I want to change the target language between turns.

| Example | Rule | Given | When | Then |
| --- | --- | --- | --- | --- |
| F1-E13 | F1-AC6 | Default mode or older engine, running in English | Select Japanese | Save Japanese and restart as before. |
| F1-E14 | F1-AC6 | Trial ready in English | Select Japanese, then get confirmation | Keep English until confirmed. Save Japanese without a session restart. Keep the model and voice. |
| F1-E15 | F1-AC6 | Trial still playing a tail or engine rejects the change | Select Japanese | Keep English and show an error. Retry when idle. |
| F1-E16 | F1-AC6 | Trial waiting for Japanese | Press PTT or select French | Send neither action. Stop or lock still ends the session. |
| F1-E17 | F1-AC6 | Trial waiting for Japanese | No confirmation before the 15-second deadline | Stop with an error and retain English. Ignore a later confirmation. |
| F1-E18 | F1-AC6 | Trial confirmed Japanese | Receive a previous turn's caption or an older request's reply | Keep Japanese and keep the old caption hidden. Show the next turn normally. |
