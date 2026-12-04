# Architecture Methods

## Greenfield vs. Architecture Delta

- **Greenfield (0→1):** Identify 2–4 high-reversal-cost choices (core stack, storage, runtime topology, sync/async boundaries, external isolation). Compare `≥ 2` options, including the simplest viable one, in an `ADR-NNN`. Ask **1–3 focused `AQ<n>` questions** before locking tradeoffs. Draft `architecture.md` using [architecture-template.md](../assets/architecture-template.md).
- **Architecture Delta:** Isolate only changes to boundaries, contracts, ownership, or `INV-<n>`. Write a new `ADR-NNN` with migration/rollback cost and any `Supersedes:` link (exempting `PLANNED → ENFORCED` flips and `compound`-distilled `PLANNED (target: pending-gates)` `INV-<n>` additions). Update `architecture.md` in place without editing unaffected sections.

## Required Architecture Elements

- **Dependency direction:** Keep module dependencies acyclic (for example, `cli → core`). Enforce each dependency rule with an `INV-<n>` `Executable Gate`.
- **Data ownership:** Assign one mutation owner per durable entity or state store.
- **High-blast-radius map (target `≤ 6` grouped entries):** Group paths by directory or glob for human diff inspection in `change-review`. Cover all five risk categories: migrations, auth/secrets, core state machines, public wire contracts, and CI/release scripts.
- **Invariants & quality attributes (`INV-<n>`):** Capture critical reliability, consistency, security, and performance constraints as `INV-<n>` (or `ADR-NNN`). Name an `Executable Gate` or `Irreducible judgment` (with reason) for each. Use status `ENFORCED`, `PLANNED (target: <slug or pending-gates>)`, or `RETIRED (ADR-NNN)`.

## Architecture-Driven Phase Splitting

If active `product-design.md` spans too many coupled boundaries or unproven foundations for safe single-pass delivery:

1. Propose ordered delivery stages (`Stage 1..N`) with an explicit architecture exit gate per stage.
2. Map every `F<n>` and `SC<n>` to exactly one stage (zero orphans, zero duplicates).
3. Record boundary-shaping rationale in an `ADR-NNN` (citing the target archived umbrella slug and phase slugs rather than a live `active/` link that moves during the split). Get explicit user approval. Hand back to `product-design` to mark the umbrella doc `SUPERSEDED` and split it into `active/` and `planned/`.
