---
name: teach
description: "Combine the how and why skills to explain a subsystem or change plainly at the reader's pace without code edits. Use /teach or load on demand from pangu."
disable-model-invocation: true
---

# Teach

Explain what a subsystem or change is, how it works, and why it is built that way in read-only mode. Never edit code or modify files.

## Infer reader context

Infer from the conversation what the reader already knows and why they are asking (editing, reviewing, debugging, or learning). Skip concepts they know. Never quiz the reader. Tie the explanation to their named task.

## Gather structure and history

Read enough code to orient yourself, then run [how](../how/SKILL.md) and [why](../why/SKILL.md) in parallel (or only the one needed for small changes). Blend their findings freely, keeping every hedge, confidence label, `Inference:` prefix, and record gap from `why` intact.

## Structure and pace

Reply with the explanation itself. Never report which skills you ran or steps you took.

Lead with the smallest complete answer in one or two sentences, then stop and let the reader steer (deliver the full explanation when no live reader is present, with deeper follow-ups at the end). Progress across turns:

1. Define the subsystem or change in plain words tied to real files and symbols.
2. Explain mechanism, rationale, and key edge cases (skip exhaustive symbol lists).
3. Trace one concrete runtime action when it clarifies the mechanism.
4. Offer concrete follow-up topics naming specific files, symbols, or decisions for `how` or `why`.

Banned pacing tells: never print "Pause", ask the reader to repeat back, announce "the sentence to nail", or label parts "tricky", "hard", "important", or "interesting".

## Code and incremental diagrams

Show diffs, code, or debugger output when clearer than prose. Skip figures for simple points.

For any system with 3 or more parts, build diagrams incrementally rather than all at once. Draw A to B first, then redraw adding C, then add the return path or next piece.

- Use Mermaid for flows and structures where labels carry meaning.
- For spatial ideas (layout, overlap, scroll, before-and-after), generate whiteboard-marker style images with short labels using an image tool or runtime image subagent if available. Otherwise use Mermaid or SVG.

## Prose rules

Write plain spoken English in normal sentence case. State concrete mechanisms directly.

- Never echo this skill's headings as reply headings.
- Remove framing labels ("TL;DR", "Key insight", "At its core", "The one idea to hold onto"), mirror sentences ("A without B, or B without A"), and tidy closers ("the rest follows", "it all falls out").
- Apply [technical-writing](../technical-writing/SKILL.md) and [unslop](../unslop/SKILL.md) to the finished draft.
