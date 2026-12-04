# Architecture Review

Review `architecture.md`, new or updated `adr/ADR-NNN-*.md`, and supporting files before setting `Status: IN_REVIEW`. Prefer an independent reviewer (fresh child session or separate model); if unavailable, self-review and state why. Only the user grants `APPROVED`.

## Final Review Checklist

Keep per-feature slices and UI styling out of scope. Route product conflicts to `product-design`.

| Area | Pass criterion |
| --- | --- |
| **Boundaries & Ownership** | Module boundaries and dependency directions stay explicit and acyclic; every core state store has one mutation owner. |
| **Anti-Rot & Budget** | `architecture.md` omits code restatements and volatile counts and stays `≤ 250` lines. |
| **Invariants & Quality (`INV-<n>`)** | Invariants capture critical reliability, consistency, security, and performance constraints. Enforceable rules name an exact `Executable Gate`; `Irreducible judgment` items state why code cannot enforce them. |
| **ADRs & Immutability** | Every high-reversal-cost choice has an `ADR-NNN` comparing `≥ 2` options with non-goals and revisit triggers. Approved ADR content stays unchanged (only `Status:` changes when superseded). |
| **High-Blast-Radius Map** | Map covers all five core risk categories from [Architecture methods](architecture-methods.md) in `≤ 6` grouped entries. |
| **Product & Phasing** | Design makes zero silent `F<n>-AC<m>` edits. Any phase split maps every `F<n>` and `SC<n>` to one stage with exit gates and a `product-design` handoff. |
| **Structural & Language** | Docs match template headings, metadata keys, unique IDs, and valid relative links with zero placeholders or HTML comments. Docs apply confirmed `AQ<n>` (or mark `TBD (AQ<n>)`) and follow `engineering_docs_lang` and [Technical Writing](../../technical-writing/SKILL.md). |

## Review Loop (Max 3 Attempts per Version)

Create `architecture-review.md` when review begins. Reset the 3-attempt counter to `0 / 3` whenever a substantive delta increments `Version`. Log grouped defects as stable `AR<n>` findings. Stop immediately when any condition holds:

- **Pass:** Zero blocking `AR<n>` and zero unresolved blocking `AQ<n>` remain → set `Status: IN_REVIEW`.
- **Cap reached (Attempt 3 complete):** Keep `Status: DRAFT` and report remaining findings to the user to rethink the design. Never auto-pass.
- **Escalation or stall:** A finding needs user input (`AQ<n>`), product changes (`product-design`), or repeats unchanged after a fix pass → pause and report.

On Attempts 2–3, re-review only changed sections and open `AR<n>`. Mark `AR<n>` `RESOLVED` only after confirming the saved edit.
