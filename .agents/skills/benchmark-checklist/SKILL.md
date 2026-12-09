---
name: benchmark-checklist
description: "Audit any performance number across seven checks before you report or act on it: limiter, production tuning, physical limits, error counts, repeat stability, end-to-end share, and verified work execution. Run /benchmark-checklist or invoke from perf-forensics or verify."
disable-model-invocation: true
---

# Benchmark checklist

Audit every speedup, regression, throughput, latency, benchmark script, or option comparison before reporting or acting on it.

## Quick ballpark exception

When the user asks for a quick ballpark only, record one timed run completing checks 4 and 7 and label it as one run. Never use a ballpark to pick between options. Run the full checklist if it looks wrong.

## Pre-measurement setup

- Write down the exact claim you expect to ship, the decision it drives, and the noise floor.
- Inspect what the script times, counts, and excludes.
- Compare `uptime` load against core count. Stop only background processes owned by the current run (never kill unrelated user or system processes). Note any unavoidable background load.
- When freezing a baseline script for `perf-forensics` before a candidate exists, vet checks 2, 4, and 7 first. Run the full 7-check paired audit once a candidate exists.

## Seven checks

Answer every check from real runs:

1. **Limiter.** Profile in a separate unreported run and map the limiting resource (CPU, disk, network, syscalls, or saturated load generator) to its exact resource or source path.
2. **Production tuning.** Run every side with release builds, production flags, batching, realistic caches, pools, and identical versions and datasets. Tune any untuned limiter and re-measure. If one side cannot be tuned, report `inconclusive`. When adopting an option, never excuse an untuned comparison with a narrower claim.
3. **Physical limits.** Check math against bandwidth, core counts, and component runtime share. Investigate cache hits, no-ops, or bugs if numbers exceed physical limits.
4. **Errors.** Count failed requests, non-success responses, timeouts, and retries, and verify expected outputs. Add error counts to the script if missing.
5. **Repeatability.** Run at least 5 counterbalanced or randomized pairs (for example `A, B, B, A` order across pairs). Report median and full range. Report `no measurable difference` when the gap stays within noise. Use paired statistics for close calls.
6. **End-to-end relevance.** Measure the full user-facing path under realistic data size and concurrency alongside any microbenchmark, and report its share of total latency.
7. **Work execution.** Verify concrete work inside the timed window (requests served, rows written, bytes read) and rule out unconsumed iterators, unawaited promises, timeouts, or dead-code elimination.

## Report

Lead with five fields:

- **Verdict.** `faster`, `slower`, `no measurable difference`, or `inconclusive`.
- **Primary number.** Median and exact unit (or single measurement for a ballpark).
- **Run count.** Number of timed runs or pairs.
- **Range.** Lowest and highest measurements (omit for single-run ballpark).
- **Limiter.** Bounding resource or source path (or `n/a (single-run ballpark)`).

Report `inconclusive` naming the exact gap whenever a side ran untuned, or when errors, work execution, or (for full audits) the limiter are unverified. Report microbenchmark share of total latency. Keep PR bodies to one primary number and link full evidence.
