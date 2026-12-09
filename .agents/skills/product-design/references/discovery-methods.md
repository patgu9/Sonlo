# Discovery and specification examples

Worked examples for [the product-design skill](../SKILL.md). Keep `SC<n>`, `F<n>-AC<m>`, and `F<n>-E<m>` IDs explicit so downstream `architect`, `tdd`, and `verify` workers can trace every case.

## Problem framing: bad versus good

- **Bad.** "Users lack a CSV export button and reporting is slow."
- **Good.** "Every Monday before the 09:00 ops review, support leads copy 40 to 60 unresolved tickets from the web table into a spreadsheet by hand. Manual copying drops custom tags and takes 25 minutes per lead."
- **Evidence.** Direct observation of 2 Monday ops reviews (`2026-04-06`, `2026-04-13`). `Inference:` Removing manual copy-paste eliminates dropped tags during Monday prep. Hypothetical: Regional leads in EU face the same weekly workflow (not yet observed).

## Success criteria: `Pre-ship` versus `Post-launch`

### Startup mode example

| ID | Check window | Desired outcome and pass condition | Measurement context and method |
| -- | ------------ | ---------------------------------- | ------------------------------ |
| SC1 | Post-launch | Export completion rate rises from 62% baseline to `>= 85%` (`completed / started`) | Support leads over 14 days post-release via `export_started` and `export_completed` events (baseline from March analytics) |
| SC2 | Pre-ship | Export of 1,000 tickets finishes in `<= 3 s` locally with 0 dropped custom tags and emits both export events | Local end-to-end run against 1,000-row fixture (latency and integrity guardrail) |
| SC3 | Post-launch | Export error rate stays `<= 0.5%` (`failed / started`), baseline `TBD` | All workspaces over 14 days post-release via server error logs (guardrail) |

- `SC3`'s unknown baseline is a **non-blocking `TBD`**.
- An unresolved limit such as "max exported rows = `TBD`" in `F1-AC1` is a **blocking `TBD`** that must settle before `architect` starts.

### Builder mode example

| ID | Check window | Desired outcome and pass condition | Measurement context and method |
| -- | ------------ | ---------------------------------- | ------------------------------ |
| SC1 | Pre-ship | Running `cli export --format csv` writes a valid UTF-8 CSV containing all 50 fixture tickets and exits 0 | Observable CLI run verified against fixture snapshot |

## Three-approach comparison (discussion only)

| Approach | User journey | Value | Effort | Risk |
| --- | --- | --- | --- | --- |
| 1. Status quo | Leads copy rows manually into spreadsheets | None (keeps 25-minute weekly pain) | S | Low |
| 2. Minimal-change | One-click CSV export of the filtered table | Eliminates copy-paste and preserves custom tags | S | Low |
| 3. Cleanest standard | Saved report templates with scheduled email delivery | Automates recurring ops reports beyond Monday prep | L | Medium |

## Clarification and unattended default patterns

### Interactive product fork

> **Question.** When an export exceeds the row cap, how should the system respond?
> - **Option A (Recommended).** Reject the request with an explicit limit error and leave existing exports untouched. Avoids silent truncation in ops reports.
> - **Option B.** Export the first `N` rows and append a warning banner. Faster for quick checks, but risks silent partial counts.

### Ambiguous boundary probe

> Should `https://example.com/a` and `https://example.com/a/` count as the same URL or two distinct bookmarks? Recommended default: treat trailing slashes as distinct unless normalization is requested, because some origins route them differently.

### Unattended assumption format

- `Assumed default (TBD): Max 5,000 rows per synchronous CSV export, keeps p95 generation under 3 s without adding async job storage.`

## Specification by example formats

### 1. Single-step 5-column table (both sides of a boundary)

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| --- | --- | --- | --- | --- |
| F1-E1: Accepted boundary | F1-AC1 | Workspace has 9 active webhooks (limit `<= 10`) | Admin adds 1 valid webhook | API creates the webhook and active count becomes 10 |
| F1-E2: Rejected next value | F1-AC1 | Workspace has 10 active webhooks (limit `<= 10`) | Admin adds 1 valid webhook | API rejects with limit error and active count stays 10 |

### 2. Multi-factor decision table

| Example | Related rule | Plan tier | Export rows | Format | Expected outcome |
| --- | --- | --- | --- | --- | --- |
| F2-E1: Free within cap | F2-AC1 | Free | 500 (`<= 500`) | CSV | Download succeeds with 500 rows |
| F2-E2: Free over cap | F2-AC1 | Free | 501 (`> 500`) | CSV | API rejects with upgrade prompt and creates no file |
| F2-E3: Pro within cap | F2-AC2 | Pro | 5,000 (`<= 5,000`) | CSV | Download succeeds with 5,000 rows |
| F2-E4: Pro over cap | F2-AC2 | Pro | 5,001 (`> 5,000`) | CSV | API rejects with limit error and creates no file |

### 3. Multi-step stateful inline `Given`, `When`, and `Then` blocks

- **F3-E1 (F3-AC1): Retry at exact 60 s boundary after lost response preserves idempotency.**
  - **Given** order `ord_1` is `Pending` with idempotency key `k_1` (window `<= 60 s`).
  - **When** the first charge succeeds on the gateway, the response times out after 5 s, and the client retries with `k_1` at exactly 60 s.
  - **Then** the gateway charges once, `ord_1` moves to `Paid`, and the retry returns the original receipt ID without a duplicate charge.
- **F3-E2 (F3-AC1, F3-AC2): Expired retry key past 60 s rejects duplicate attempt.**
  - **Given** order `ord_1` moved to `Paid` under key `k_1` created 61 s ago (window `<= 60 s`).
  - **When** a retry arrives with key `k_1` after 61 s.
  - **Then** the system rejects with `idempotency_key_expired` and leaves the balance unchanged.

### 4. State transition table (4 or more states)

| Example | Related rule | From state | Event | Guard | Next state | Observable result |
| --- | --- | --- | --- | --- | --- | --- |
| F4-E1: Submit job | F4-AC1 | Draft | Submit | Required fields present | Queued | API returns job ID to caller |
| F4-E2: Start job | F4-AC2 | Queued | Worker starts | Slot available | Running | Status shows `Running` and start timestamp |
| F4-E3: Complete job | F4-AC3 | Running | Finish | All rows written | Completed | Download link stays active for 24 h |
| F4-E4: Retry below cap (`Retries = 2`) | F4-AC4 | Running | Error | Retries `< 3` (example: 2) | Queued | Retry count increments to 3 and job re-queues |
| F4-E5: Fail at retry cap (`Retries = 3`) | F4-AC4 | Running | Error | Retries `>= 3` (example: 3) | Failed | Error reason is recorded and partial file is deleted |

### 5. Non-deterministic AI output specification

- **F5-E1 (F5-AC1): Representative input and safe fallback.**
  - **Given** a support thread containing an order ID and refund request.
  - **When** the user requests a draft reply.
  - **Then** the UI inserts an editable draft labeled `AI draft` and never sends automatically. It rejects any draft naming an order ID absent from the thread. If generation fails or times out after 10 s, it shows a blank reply box with a visible notice.

### 6. Caller-as-user snippet (libraries and CLIs)

```ts
// Public caller contract for F1-AC1
const result = await exportCsv({ workspaceId: "ws_1", maxRows: 5000 });
if (!result.ok) {
	// Typed error code caller branches on: "LIMIT_EXCEEDED" | "EMPTY_RESULT"
	console.error(result.code);
}
```
