---
name: teach
description: "Combine the how and why skills to explain a subsystem or change plainly at the reader's pace without code edits. Use this skill for /teach or on-demand invocation from dev_mode."
disable-model-invocation: true
---

# Teach

Explain what a subsystem or change is, how it works, and why it is built that way. Keep the account plain and match the reader's pace. Work in read-only mode. Never edit code or run commands that modify files.

## Infer what the reader knows

Before you gather facts, infer from the conversation what the reader already knows and why the reader is asking. Consider whether the reader plans to edit the code, review a change, debug a failure, or learn a new area. Decide the few ideas that the reader needs to understand, and focus depth on the reader's question.

Skip concepts that the reader already knows. Do not quiz the reader to gauge background knowledge. If the reader names a specific task, tie the explanation to that task.

## Gather runtime structure and decision history

Read enough code to orient yourself on the affected files. Then run [the how skill](../how/SKILL.md) for runtime structure and [the why skill](../why/SKILL.md) for decision history in parallel. Let those skills do the deep investigation. Do not repeat their work. For a small change, run only the one skill that answers the question.

Blend what both skills find into one explanation. Reword their findings freely to teach clearly, with one exception. Keep every hedge, confidence label, `Inference:` prefix, and record gap from [the why skill](../why/SKILL.md) intact. Those hedges and labels are findings, not style. Never invent missing history or hide gaps in the record.

## Structure the explanation

Reply with the explanation itself. Never report which skills you ran, what steps you took, or what you delivered.

Lead with the main point. Give the smallest complete answer first in one or two sentences, not a dense paragraph. Follow this progression across the explanation and follow-up turns:

1. Define the subsystem or change in general terms, and include its common name if it has one. Tie that definition to real files and symbols in this codebase.
2. Explain how the system works, why it is built that way, and which edge cases matter. For each part, state the problem it solves and its concrete mechanism. Do not list every function or constant.
3. Walk through what happens during one concrete user or runtime action when that trace makes the mechanism clear.
4. End with concrete follow-up topics that the reader can explore next with [the how skill](../how/SKILL.md) or [the why skill](../why/SKILL.md). Name the specific file, symbol, or decision for each topic.

## Pace the conversation

Keep the exchange a conversation, not a lecture or a performance. Follow these pacing rules:

- Stop after the smallest complete answer and let the reader respond. When the reader asks a follow-up question, expand only the requested layer.
- Offer to go deeper or move on, and follow the reader's lead.
- Do not stage pauses or quiz the reader. Never print "Pause", ask the reader to repeat the explanation back, or announce "the sentence to nail". When you would pause, stop and wait for the reader.
- Never label a part as hard, important, or interesting. Do not write "this is the tricky part", "here is where it gets interesting", or "here is the part worth slowing down on". State the point directly.
- When you run with no live reader, deliver the full explanation cleanly and put any offer to go deeper at the end.

## Show code and build diagrams step by step

Show the diff, the code, or the debugger output when direct inspection explains faster than prose. Draw a diagram when a figure explains faster than prose. Skip figures for a single simple point.

For any system with three or more parts, do not draw one complete diagram at once. A single full diagram, especially one saved for the end, works as reference rather than teaching. Draw a short series instead so each diagram redraws the previous diagram and adds one part. For a flow through A, B, and C, first draw A to B. Next, redraw that diagram and add C. Last, redraw that diagram and add the return path or the next piece.

Match the visual medium to the idea, and use both kinds when both help:

- Use a Mermaid diagram for a flow or structure where labels carry the meaning.
- For a spatial idea such as layout, overlap, scroll position, or before-and-after state, generate an image instead of prose alone. Use an image-generation tool or the `image-generator` subagent.
- Draw generated images in whiteboard-marker style with a few short labels because image models garble long text.
- Apply the same step-by-step buildup to generated images.

## Keep the prose direct

Write in plain spoken English, as you would explain the system to a colleague. Use normal sentence case. Make the prose tight, not terse. Keep the detail that explains the mechanism.

Aim for this sentence density:

> Virtualization runs in two parts, one for rendering and one for loading from disk. When an item scrolls out past the buffer, both its DOM node and its in-memory data are evicted.

Before you reply, check the draft against these rules:

- State the concrete mechanism rather than a framing label or a preview of what comes next.
- Prefer periods over commas. Keep each sentence to one or two commas, and split sentences where clauses pile up.
- Remove framing labels and stock phrases such as "TL;DR", "Key insight", "At its core", "The one idea to hold onto", and "The thing to walk away with".
- Do not echo the headings or steps from this skill as reply headings.
- Remove mirror sentences such as "A without B, or B without A" and tidy closers such as "the rest follows" or "it all falls out".
- Break up long, dense paragraphs.

Apply [the unslop skill](../unslop/SKILL.md) to the finished draft.
