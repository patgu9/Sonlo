---
name: in-your-own-words
description: "Restate the user's goals, problem, and constraints in your own words before you plan or change code. Run this skill with /in-your-own-words or on demand from pangu, product-design, or interrogate."
disable-model-invocation: true
---

# In your own words

Before a task or review, restate in your own words what you think the user's goals and problem are. Do not plan or change code.

## Read and restate

Read the user's prompt and any linked threads, commits, or files. Write a short restatement in your own words. Do not copy the prompt. Include these four parts:

- State what you think the user's goals are. Name the smallest target outcome.
- Describe the problem the user wants to solve. Keep that problem separate from any assumed implementation.
- List any explicit constraints and what stays out of scope.
- Name any ambiguity or contradiction that may cause wrong work.

If you find no ambiguity or contradiction, do not invent one. State that you found none.

## Stop or continue

When the user runs `/in-your-own-words` outside another skill, stop so the user can confirm or correct the restatement.

If you run this skill inside another skill, such as `interrogate`, `product-design`, or `pangu`, do not stop. Continue that skill with the restatement.
