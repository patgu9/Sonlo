---
name: reframe
description: "Teach domain terms for an unclear requirement or bug report, borrow concepts from neighboring fields, and rewrite the description. Use this skill for /reframe or when pangu or product-design invokes it on demand."
disable-model-invocation: true
---

# Reframe

Teach domain terms for any task, such as a product idea, a feature, or an unclear bug report. Use this skill on demand with `/reframe` or from `pangu`.

## Scope, sources, and output

Apply these rules on every run:

- Do not edit code or implement the task inside `reframe`.
- Start from the user's actual files, code, and description instead of a summary.
- Before you include an external link, open the page. Confirm that the page uses the cited term with the meaning you gave.
- Drop any citation that you cannot confirm.
- Write directly and omit padding.

## Separate candidate problems first

If the user's description fits more than one problem, list two or three candidate problems before the domain terms. Complete these five steps:

1. Name each candidate problem with one term.
2. Give the observable sign that tells each candidate problem apart from the others.
3. Pick the likeliest candidate problem.
4. State why you picked that candidate problem.
5. Write the rest of the response for only that candidate problem.

## Rank 8 to 12 domain terms

List 8 to 12 domain terms ranked by how much each term changes what gets built. Put the largest change first. Include these four items for each term:

- Give the term and its meaning in one plain sentence.
- Show the part of the user's description that the term names.
- Cite one real project, paper, or system that uses the term with the same meaning. Include a verified external link.
- State what the term lets the user ask an agent for.

## Borrow from neighboring fields

Name two or three neighboring fields that solved the same kind of problem under other names. Include these three items for each field:

- State what transfers to the task.
- Explain where the analogy fails.
- List the terms from that field that apply.

## Name what the user omitted

List what the user did not mention but must account for.

## Rewrite the description and stop or continue

Rewrite the user's description with the new terms.

When the user runs `/reframe` outside another skill, stop after the rewritten description so the user can confirm or edit it.

If you run this skill as an on-demand pre-step inside `pangu` or `product-design`, continue into the active stage or playbook with the rewritten description. Pause only if unresolved user or product forks remain.
